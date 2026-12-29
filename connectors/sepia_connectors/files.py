"""The file connector: Excel, CSV, JSON, JSON lines and Parquet files in a folder, read on the source's schedule like any
other source, so a sheet somebody keeps up to date keeps the records up to date. The login, `SEPIA_SOURCE_<SOURCE>_DSN`,
is the folder, as a path or a `file://` address. Nothing outside it is ever read: a profile's pattern can't hold `..` or
an absolute path, and a file or folder that links outside is skipped.

The folder can also be in a file store (`lake`): give the store's own login, such as Google Drive's or OneDrive's with
its `folder`. Google Sheets there are read as Excel. Each file read is at most 25 MB, and there at most `MOST_FILES`.

Without a profile, each file is a table: those at the top of the folder in the schema `files`, and those one folder down
in a schema named after that folder. A table's name is the file's name without its extension, in lowercase letters,
digits and underscores.

In a workbook each visible sheet is a table, with more than one column if any sheet has. The only one, or the one still
called Sheet1 (or Tabelle1, and so on), has the workbook's name, and the others that name and their own, such as
`files.prices_spare_parts`. A sheet formatted as a table in Excel is that table, without its totals row. In any other the
headings are found, so a title above them is left out. Formulas are read as the value Excel last worked out.

A CSV shaped like a ready profile, such as an OpenSanctions `targets.simple` export, is read
with it. A source's profile, `connectors/<source>.yaml`, can instead name its tables, each a file or a pattern of them:

    connector: lists
    type: files
    security: { level: public }
    files:
      tables:
        sanctions.targets_simple:             # schema.table
          ready: opensanctions_targets_simple # a ready profile: its format, columns and key
          files: targets.simple.csv           # a file, or a pattern such as exports/*.csv, inside the folder
        prices.daily:
          files: "prices/*.csv"
          format: csv                         # excel, csv, json, jsonl or parquet; from the extension if left out
          delimiter: ";"                      # found from the header if left out
          encoding: latin-1                   # utf-8 if left out
          key: [sku, day]
          columns: { sku: string, day: date, price: decimal }   # any column not named has its type found
        prices.weekly:
          files: "weekly/*.xlsx"
          sheet: Prices                       # which sheet; the only one, or Sheet1, if left out
          header: 4                           # the row its headings are on; found if left out

Each table also has `_file`, the file a row came from, and `_file_modified`, when that file last changed, in UTC. A
binding that reads by what changed tracks `_file_modified`, and then only the files that changed since the last read
are read again: a file is unchanged when its contents are, whatever its modified time says. When that's every file of the
table, as it is for a table of one file, it's a whole read, so a row taken out of the file goes. Otherwise a row that's
gone, or a deleted file's rows, stay until the next whole read, every `full_every` syncs.

A column's type comes from the profile, or else from the values in its first rows: whole numbers, decimals, `true` and
`false`, dates (YYYY-MM-DD) or times (ISO 8601, read as UTC without a zone) when every value there is one, and text
otherwise. Text keeps an empty value as an empty string, as a CSV holds it. An empty cell in Excel is no value.

A value in a file is data, so nothing here quotes one: a file that won't read says which file, and which line or
record, and what to change, and never what's in it. Nor does anything here say where the folder is.
"""

import csv
import fnmatch
import hashlib
import io
import json
import os
import re
import tempfile
from dataclasses import dataclass, field
from datetime import date, datetime, timezone
from pathlib import Path, PurePosixPath, PureWindowsPath
from urllib.parse import unquote, urlsplit

import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.csv as pcsv
import pyarrow.parquet as pq

from . import office
from .base import TIME, Changes, Column, Connector, Entity, OwnError, still_going
from .lake.common import Unanswered

FORMATS = {
    ".csv": "csv", ".tsv": "csv", ".json": "json", ".jsonl": "jsonl", ".ndjson": "jsonl", ".parquet": "parquet",
    ".xlsx": "excel", ".xlsm": "excel",
}
GOOGLE_SHEET = "application/vnd.google-apps.spreadsheet"
# The most files of a file store that are read as tables, since each is fetched to know its columns.
MOST_FILES = 200
# What Excel, Google Sheets and the like call a workbook's first sheet until somebody names it.
FIRST_SHEET = re.compile(r"(sheet|tabelle|tabellenblatt|feuil|feuille|hoja|foglio|blad|planilha|folha|arkusz|ark|list) ?1", re.IGNORECASE)
# The column that says when a row's file last changed, which a binding reads by what changed tracks.
CHANGED = "_file_modified"
# A sample of a table made of more files than this reads this many of them.
SAMPLED_FILES = 20
EXTRA = [("_file", pa.string()), (CHANGED, TIME)]
# How many rows a column's type is found from.
INFER_ROWS = 10_000

TYPES = {
    "string": pa.string(),
    "text": pa.string(),
    "integer": pa.int64(),
    "decimal": pa.float64(),
    "boolean": pa.bool_(),
    "date": pa.date32(),
    "timestamp": TIME,
}
# Each type's name, as `discover` gives it, and back, so a read can take the types its discovery found.
NAMES = {pa.string(): "string", pa.int64(): "int64", pa.float64(): "double", pa.bool_(): "bool", pa.date32(): "date32[day]", TIME: "timestamp[us]"}
BY_NAME = {name: ty for ty, name in NAMES.items()}

# Ready profiles: a list or export whose shape is known, read with its key and its columns' types.
READY = {
    # OpenSanctions' simplified CSV of every entity a dataset lists: one row each, with `;` between aliases, countries
    # and identifiers, and each programme and listing date in `sanctions`. Every column is text.
    "opensanctions_targets_simple": {
        "format": "csv",
        "files": "targets.simple.csv",
        "key": ["id"],
        "columns": {
            name: "string"
            for name in [
                "id", "schema", "name", "aliases", "birth_date", "countries", "addresses", "identifiers", "sanctions",
                "phones", "emails", "program_ids", "dataset", "first_seen", "last_seen", "last_change",
            ]
        },
        # What a file's header has to hold to be read with this profile. `program_ids` came later, so it's optional.
        "recognised_by": {
            "id", "schema", "name", "aliases", "birth_date", "countries", "addresses", "identifiers", "sanctions",
            "phones", "emails", "dataset", "first_seen", "last_seen", "last_change",
        },
    },
}

INTEGER = re.compile(r"[+-]?(0|[1-9][0-9]*)")
DECIMAL = re.compile(r"[+-]?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][+-]?[0-9]+)?")
DAY = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}")
MOMENT = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}[T ][0-9]{2}:[0-9]{2}(:[0-9]{2}(\.[0-9]+)?)?(Z|[+-][0-9]{2}:?[0-9]{2})?")
# The shapes a column's type is found from, stricter than what a declared type takes.
WHOLE = re.compile(r"-?(0|[1-9][0-9]*)")
NUMBER = re.compile(r"-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?")
TRUE, FALSE = {"true", "t", "yes", "y", "1"}, {"false", "f", "no", "n", "0"}


class FileError(OwnError):
    """A file, a pattern or the folder couldn't be read. It says which file, line or pattern, in Sepia's words, and never
    a value or where the folder is."""


class OnDisk:
    """A file in a folder on this machine."""

    def __init__(self, path: Path, name: str):
        self._path = path
        # Where it is in the source's folder, written with `/`, which is all an error or a row says of where it is.
        self.path = name
        self.suffix = path.suffix.lower()
        self.format = FORMATS.get(self.suffix)

    def read(self) -> bytes:
        return self._path.read_bytes()

    def modified(self) -> datetime:
        return datetime.fromtimestamp(self._path.stat().st_mtime, tz=timezone.utc).replace(tzinfo=None)

    def digest(self) -> str:
        """What changes when the file's contents do."""
        sha = hashlib.sha256()
        with open(self._path, "rb") as f:
            for block in iter(lambda: f.read(1 << 20), b""):
                sha.update(block)
        return sha.hexdigest()


class InStore:
    """A file in a file store, as its listing gave it. It's fetched only when it's read."""

    def __init__(self, backend, listed: dict):
        self._backend, self._listed = backend, listed
        self.path = listed["path"]
        self.suffix = PurePosixPath(self.path).suffix.lower()
        self.format = FORMATS.get(self.suffix)
        # A Google Sheet's name has no extension, and what looks like one is part of its name.
        if listed.get("kind") == GOOGLE_SHEET:
            self.suffix, self.format = "", "excel"

    def read(self) -> bytes:
        return self._backend.fetch(self.path)[0]

    def modified(self) -> datetime:
        when = self._listed.get("modified") or datetime(1970, 1, 1)
        return when.astimezone(timezone.utc).replace(tzinfo=None) if when.tzinfo else when

    def digest(self) -> str:
        """The store's own mark of the file's version, so a file that hasn't changed isn't fetched to find out."""
        listed = self._listed
        return str(listed.get("etag") or f"{listed.get('modified')} {listed.get('size')}")


def _spread(rows: pa.Table, most: int) -> pa.Table:
    """Up to this many rows, from all over a table rather than its start, with its first and its last."""
    held = rows.num_rows
    if held <= most:
        return rows
    return rows.take(pa.array([n * (held - 1) // max(1, most - 1) for n in range(most)], pa.int64()))


def stem_of(item) -> str:
    name = PurePosixPath(item.path).name
    return name[: -len(item.suffix)] if item.suffix else name


def _matches(pattern: str, path: str) -> bool:
    """Whether a file store's path is one a pattern names, folder by folder, as a pattern on disk reads."""

    def fits(wanted: tuple, given: tuple) -> bool:
        if not wanted:
            return not given
        if wanted[0] == "**":
            return any(fits(wanted[1:], given[n:]) for n in range(len(given) + 1))
        return bool(given) and fnmatch.fnmatchcase(given[0], wanted[0]) and fits(wanted[1:], given[1:])

    return fits(PurePosixPath(pattern).parts, PurePosixPath(path).parts)


@dataclass
class Table:
    schema: str
    name: str
    files: list
    format: str
    delimiter: str | None = None
    encoding: str = "utf-8"
    key: list[str] = field(default_factory=list)
    # Types the profile gives, by column, which nothing changes.
    declared: dict[str, pa.DataType] = field(default_factory=dict)
    # The columns every file has to hold: those the profile names, and what a ready profile is recognised by.
    required: set[str] = field(default_factory=set)
    # For a JSON file that's an object: the key holding its records.
    records: str | None = None
    # For Excel: the sheet, and the row its headings are on, when they aren't to be found.
    sheet: str | None = None
    heading: int | None = None


def plain(text: str) -> str:
    """A name in lowercase letters, digits and underscores."""
    name = re.sub(r"[^a-z0-9]+", "_", text.lower()).strip("_")
    return name if name and not name[0].isdigit() else f"t_{name}"


def folder_of(dsn: str) -> Path:
    """The folder a login names: a path, or a `file://` address."""
    text = dsn.strip()
    if text.lower().startswith("file:"):
        parts = urlsplit(text)
        text = unquote(parts.path)
        # file:///D:/data is D:/data on Windows.
        if re.match(r"/[A-Za-z]:", text):
            text = text[1:]
        if parts.netloc and parts.netloc != "localhost":
            raise FileError("a file:// address names a folder on this machine, so it can't name another host")
    return Path(text)


def check_pattern(pattern: str) -> str:
    """A profile's file or pattern, which can only name files inside the source's folder."""
    text = str(pattern).strip()
    windows = PureWindowsPath(text)
    posix = PurePosixPath(text)
    if not text or "\\" in text or posix.is_absolute() or windows.is_absolute() or windows.drive or windows.anchor:
        raise FileError(f"the pattern `{text}` has to be a path inside the source's folder, written with `/`, such as exports/*.csv")
    if any(part == ".." for part in posix.parts):
        raise FileError(f"the pattern `{text}` reaches outside the source's folder with `..`, which a file source never does")
    return text


class Files(Connector):
    def __init__(self, dsn: str, profile: dict | None = None):
        # A file store's login, or a folder on this machine.
        self.store = None
        if re.match(r"(https?|sftp)://", dsn.strip(), re.IGNORECASE):
            from .lake import backend_of

            self.store = backend_of(dsn)
        else:
            self.root = folder_of(dsn)
        self._listed: list[InStore] | None = None
        # The last file read, and the last workbook's sheets, since a workbook's tables are read one after another.
        self._held: tuple[str, bytes] | None = None
        self._book: tuple[tuple, list[office.Sheet]] | None = None
        # Reading only what changed: the column tracked, the last read's mark, and the mark this read leaves.
        self.track: str | None = None
        self.since: str | None = None
        self.high_water: str | None = None
        self.profile = (profile or {}).get("files") or {}
        if not isinstance(self.profile, dict):
            raise FileError("the profile's `files` section has to be a mapping, with `tables`")
        self._types: dict[tuple[str, str], dict[str, pa.DataType]] = {}
        self._totals: dict[tuple[str, str], int | None] = {}
        # The last table a lookup read whole, since one is often asked about several columns.
        self._whole: dict[tuple[str, str], pa.Table] = {}
        # Tables whose files wouldn't read, with why, so one broken file doesn't hide the rest of the folder.
        self._broken: dict[tuple[str, str], str] = {}
        # Whether a read by what changed read every file of its table.
        self._reread = False

    # The folder, and what's in it

    def _base(self) -> Path:
        if not self.root.is_dir():
            raise FileError("the source's folder isn't there, or isn't a folder Sepia may read")
        return self.root.resolve()

    def _inside(self, base: Path, path: Path) -> bool:
        """Whether a path, once any link in it is followed, is still in the folder."""
        try:
            path.resolve().relative_to(base)
            return True
        except (ValueError, OSError):
            return False

    def _readable(self, base: Path, path: Path) -> bool:
        name = path.name
        return path.is_file() and not name.startswith((".", "~")) and self._inside(base, path)

    def _items(self) -> list:
        """The files at the top of the folder and one folder down that a table can be read from, in order."""
        if self.store is not None:
            return [i for i in self._in_store() if i.path.count("/") <= 1]
        base, out = self._base(), []
        for entry in sorted(base.iterdir()):
            if entry.is_dir() and not entry.name.startswith(".") and self._inside(base, entry):
                out.extend(OnDisk(f, f"{entry.name}/{f.name}") for f in sorted(entry.iterdir()) if f.suffix.lower() in FORMATS and self._readable(base, f))
            elif entry.suffix.lower() in FORMATS and self._readable(base, entry):
                out.append(OnDisk(entry, entry.name))
        return out

    def _in_store(self) -> list[InStore]:
        """Every file of the store's folder that can hold a table, listed once."""
        if self._listed is None:
            files, _ = self.store.listing(None)
            found = [InStore(self.store, f) for f in files if not any(p.startswith((".", "~")) for p in f["path"].split("/"))]
            self._listed = sorted((i for i in found if i.format), key=lambda i: i.path)
        return self._listed

    def _named(self, pattern: str) -> list:
        """The files a profile's pattern names."""
        if self.store is not None:
            return [i for i in self._in_store() if _matches(pattern, i.path)]
        base = self._base()
        return [OnDisk(p, p.relative_to(base).as_posix()) for p in sorted(base.glob(pattern)) if self._readable(base, p)]

    def _bytes(self, item) -> bytes:
        if self._held is None or self._held[0] != item.path:
            self._held = None
            self._held = (item.path, item.read())
        return self._held[1]

    def _declared_tables(self) -> list[Table]:
        tables = []
        declared = self.profile.get("tables") or {}
        if not isinstance(declared, dict):
            raise FileError("the profile's `files.tables` has to be a mapping of `schema.table` to what it reads")
        for full, spec in declared.items():
            spec = dict(spec or {})
            schema, _, name = str(full).partition(".")
            if not name or plain(schema) != schema or plain(name) != name:
                raise FileError(f"`{full}` has to be named schema.table, in lowercase letters, digits and underscores")
            ready = {}
            if spec.get("ready"):
                if spec["ready"] not in READY:
                    raise FileError(f"there's no ready profile called `{spec['ready']}`. There's: {', '.join(READY)}")
                ready = READY[spec["ready"]]
            pattern = check_pattern(spec.get("files") or ready.get("files") or "")
            files = self._named(pattern)
            fmt = spec.get("format") or ready.get("format") or (files[0].format if files else None) or FORMATS.get(PurePosixPath(pattern).suffix.lower())
            if fmt not in ("excel", "csv", "json", "jsonl", "parquet"):
                raise FileError(f"`{full}` needs a `format`: excel, csv, json, jsonl or parquet")
            columns = {**(ready.get("columns") or {}), **(spec.get("columns") or {})}
            unknown = [c for c, t in columns.items() if t not in TYPES]
            if unknown:
                raise FileError(f"`{full}` gives a type the file connector doesn't know to {', '.join(unknown)}. Use one of: {', '.join(TYPES)}")
            key = spec.get("key", ready.get("key", []))
            delimiter = spec.get("delimiter")
            if delimiter is not None and (not isinstance(delimiter, str) or len(delimiter) != 1):
                raise FileError(f"`{full}`'s delimiter has to be one character")
            heading = spec.get("header")
            if heading is not None and (not isinstance(heading, int) or isinstance(heading, bool) or heading < 1):
                raise FileError(f"`{full}`'s header has to be the number of the row its headings are on, such as 4")
            tables.append(
                Table(
                    schema, name, files, fmt, delimiter=delimiter, encoding=str(spec.get("encoding") or "utf-8"),
                    key=[key] if isinstance(key, str) else list(key), declared={c: TYPES[t] for c, t in columns.items()},
                    required=set(spec.get("columns") or {}) | set(ready.get("recognised_by") or ()), records=spec.get("records"),
                    sheet=str(spec["sheet"]) if spec.get("sheet") is not None else None, heading=heading,
                )
            )
        return tables

    def _found(self) -> list[tuple[str, str, object]]:
        """Each file as a table's schema and name. Two with the same name in one folder, such as prices.csv and
        prices.json, each say their format too."""
        found = []
        for item in self._items():
            folder = PurePosixPath(item.path).parent.name
            found.append((plain(folder) if folder else "files", plain(stem_of(item)), item))
        if self.store is not None and len(found) > MOST_FILES:
            raise FileError(f"the folder holds {len(found)} files that can be read as tables, and at most {MOST_FILES} are. Give a folder with only the ones to read")
        names = [(s, n) for s, n, _ in found]
        return [(s, f"{n}_{i.suffix.lstrip('.') or 'sheet'}" if names.count((s, n)) > 1 else n, i) for s, n, i in found]

    def _found_table(self, schema: str, name: str, item) -> Table:
        table = Table(schema, name, [item], item.format, delimiter="\t" if item.suffix == ".tsv" else None)
        if table.format == "csv":
            try:
                header = set(self._own(item.path, lambda: self._header(table, item)))
            except FileError:
                # A file that won't read says why when it's read, and doesn't stop the rest of the folder.
                header = set()
            for ready in READY.values():
                if ready["format"] == "csv" and ready["recognised_by"] <= header:
                    table.key = list(ready["key"])
                    table.declared = {c: TYPES[t] for c, t in ready["columns"].items()}
                    table.required = set(ready["recognised_by"])
                    break
        return table

    def _tables_in(self, schema: str, name: str, item) -> list[Table]:
        """A file's tables: one, or for a workbook, one for each sheet that holds one."""
        if item.format != "excel":
            return [self._found_table(schema, name, item)]
        try:
            sheets = self._own(item.path, lambda: self._sheets(item))
        except FileError:
            sheets = []
        if not sheets:
            # Listed as it is, so reading it says what's wrong.
            return [self._found_table(schema, name, item)]
        out, taken = [], set()
        for sheet in sheets:
            called = name if len(sheets) == 1 or FIRST_SHEET.fullmatch(sheet.name.strip()) else plain(f"{name} {sheet.name}")
            called = next(c for c in (called, *(f"{called}_{n}" for n in range(2, len(sheets) + 2))) if c not in taken)
            taken.add(called)
            table = self._found_table(schema, called, item)
            table.sheet = sheet.name
            out.append(table)
        return out

    def _found_tables(self) -> list[Table]:
        """Each file at the top of the folder, or one folder down, as a table of its own, or as one for each sheet."""
        return [table for schema, name, item in self._found() for table in self._tables_in(schema, name, item)]

    def _tables(self) -> list[Table]:
        return self._declared_tables() if "tables" in self.profile else self._found_tables()

    def _table(self, schema: str, name: str) -> Table:
        """One table by its name, opening only the files that could hold it."""
        if "tables" in self.profile:
            for table in self._declared_tables():
                if table.schema == schema and table.name == name:
                    return table
            raise FileError(f"{schema}.{name} isn't a table in the source's folder")
        books = []
        for in_schema, called, item in self._found():
            if in_schema != schema:
                continue
            if called == name and item.format != "excel":
                return self._found_table(schema, name, item)
            if item.format == "excel" and (called == name or name.startswith(f"{called}_")):
                books.append((called, item))
        # The workbook whose name is nearest first, so prices_2026.xlsx is asked before a sheet of prices.xlsx.
        for called, item in sorted(books, key=lambda b: -len(b[0])):
            tables = self._tables_in(schema, called, item)
            found = next((t for t in tables if t.name == name), None)
            # Its only sheet, asked for by the name it had when there were others.
            if found is None and len(tables) == 1 and tables[0].sheet and plain(f"{called} {tables[0].sheet}") == name:
                found = tables[0]
                found.name = name
            if found:
                return found
            if called == name:
                names = ", ".join(f"{schema}.{t.name}" for t in tables)
                raise FileError(f"`{item.path}` has several sheets now, each a table: {names}. Read the one that's meant, or name its `sheet` in the source's profile")
        if books:
            called, item = max(books, key=lambda b: len(b[0]))
            raise FileError(f"`{item.path}` has no sheet that's {schema}.{name} any more. Give the sheet its name back, or read the table it's now")
        raise FileError(f"{schema}.{name} isn't a table in the source's folder")

    # Reading one file into columns of text, or for Parquet, of its own types

    def _text(self, table: Table, item) -> bytes:
        """A text file's bytes as UTF-8, without a byte order mark."""
        data = self._bytes(item)
        if data.startswith(b"\xef\xbb\xbf"):
            data = data[3:]
        encoding = table.encoding.lower().replace("_", "-")
        try:
            if encoding in ("utf-8", "utf8"):
                data.decode("utf-8")
                return data
            return data.decode(encoding).encode("utf-8")
        except LookupError:
            raise FileError(f"`{table.schema}.{table.name}`'s encoding isn't one Sepia knows. Use one such as utf-8, latin-1 or cp1252") from None
        except UnicodeDecodeError as e:
            line = data[: e.start].count(b"\n") + 1
            raise FileError(f"`{item.path}` isn't {table.encoding} at line {line}. Set the table's `encoding` in the source's profile, such as `encoding: latin-1`") from None

    def _delimiter(self, table: Table, first_line: str) -> str:
        if table.delimiter:
            return table.delimiter
        counts = {d: first_line.count(d) for d in (",", ";", "\t", "|")}
        best = max(counts, key=counts.get)
        return best if counts[best] > 0 else ","

    def _header(self, table: Table, item) -> list[str]:
        data = self._text(table, item)
        first = data.split(b"\n", 1)[0].decode("utf-8").rstrip("\r")
        row = next(csv.reader([first], delimiter=self._delimiter(table, first)), [])
        return office.unique_names(row)

    def _csv(self, table: Table, item) -> tuple[pa.Table, list[int] | None]:
        data = self._text(table, item)
        first = data.split(b"\n", 1)[0].decode("utf-8").rstrip("\r")
        delimiter = self._delimiter(table, first)
        names = self._header(table, item)
        if not names:
            raise FileError(f"`{item.path}` has no header row. A CSV's first line names its columns")
        try:
            read = pcsv.read_csv(
                io.BytesIO(data),
                read_options=pcsv.ReadOptions(column_names=names, skip_rows=1),
                parse_options=pcsv.ParseOptions(delimiter=delimiter, newlines_in_values=True),
                convert_options=pcsv.ConvertOptions(column_types={n: pa.string() for n in names}, strings_can_be_null=False, quoted_strings_can_be_null=False),
            )
        except (pa.ArrowInvalid, pa.ArrowException):
            raise self._csv_problem(item, data, delimiter, len(names)) from None
        return read, None

    def _csv_problem(self, item, data: bytes, delimiter: str, width: int) -> FileError:
        """Which line of a CSV that wouldn't read is wrong, found again with Python's own reader, since what the faster
        one says quotes the line."""
        reader = csv.reader(io.StringIO(data.decode("utf-8"), newline=""), delimiter=delimiter)
        try:
            for row in reader:
                if row and len(row) != width:
                    return FileError(f"`{item.path}` line {reader.line_num} has {len(row)} values where the header names {width}. Check its quotes and delimiters")
        except csv.Error:
            return FileError(f"`{item.path}` line {reader.line_num} isn't CSV that can be read, often because of a quote that isn't closed")
        return FileError(f"`{item.path}` isn't CSV that can be read. Check it has a header row, and one delimiter throughout")

    def _json(self, table: Table, item) -> tuple[pa.Table, list[int]]:
        """JSON's records as columns of text, with the line, or for a JSON document the record, each row came from."""
        data = self._text(table, item).decode("utf-8")
        records: list = []
        places: list[int] = []
        if table.format == "jsonl":
            for n, line in enumerate(data.splitlines(), 1):
                if not line.strip():
                    continue
                try:
                    records.append(json.loads(line))
                except json.JSONDecodeError:
                    raise FileError(f"`{item.path}` line {n} isn't JSON. Each line of a JSON lines file is one object") from None
                places.append(n)
        else:
            try:
                document = json.loads(data)
            except json.JSONDecodeError as e:
                raise FileError(f"`{item.path}` isn't JSON: it stops making sense at line {e.lineno}, column {e.colno}") from None
            if isinstance(document, dict):
                if table.records:
                    document = document.get(table.records)
                    if not isinstance(document, list):
                        raise FileError(f"`{item.path}` holds no list of records under `{table.records}`")
                else:
                    lists = [v for v in document.values() if isinstance(v, list) and v and all(isinstance(r, dict) for r in v)]
                    document = lists[0] if len(lists) == 1 else [document]
            if not isinstance(document, list):
                raise FileError(f"`{item.path}` holds neither records nor a list of them")
            records = document
            places = list(range(1, len(records) + 1))
        columns: dict[str, list] = {}
        for i, record in enumerate(records):
            if not isinstance(record, dict):
                where = f"line {places[i]}" if table.format == "jsonl" else f"record {places[i]}"
                raise FileError(f"`{item.path}` {where} isn't an object with named values")
            for name in record:
                columns.setdefault(str(name), [None] * i)
            for name, values in columns.items():
                values.append(_as_text(record.get(name)))
        return pa.table({n: pa.array(v, type=pa.string()) for n, v in columns.items()}), places

    def _parquet(self, item) -> pa.Table:
        try:
            read = pq.read_table(pa.BufferReader(self._bytes(item)))
        except (pa.ArrowException, OSError):
            raise FileError(f"`{item.path}` isn't a Parquet file that can be read") from None
        columns = {}
        for name, column in zip(read.column_names, read.columns):
            columns[name] = _native(column)
        return pa.table(columns)

    def _sheets(self, item, only: str | None = None, heading: int | None = None) -> list[office.Sheet]:
        """A workbook's sheets that hold a table. One with a single column, such as a sheet of notes, doesn't count
        beside one with more."""
        asked = (item.path, only, heading)
        if self._book is None or self._book[0] != asked:
            try:
                self._book = (asked, office.sheets_of(self._bytes(item), only, heading))
            except office.OfficeError as e:
                raise FileError(f"`{item.path}` can't be read: {e}") from None
        sheets = self._book[1]
        return [s for s in sheets if len(s.columns) > 1] or sheets

    def _excel(self, table: Table, item) -> tuple[pa.Table, list[int]]:
        """A sheet as columns of text, with the row of the sheet each of its rows is on."""
        # A found table's sheet is one of those already read, and a profile's is asked for by name.
        sheets = self._sheets(item, None if table.heading is None else table.sheet, table.heading)
        if table.sheet is not None:
            sheets = [s for s in sheets if s.name == table.sheet] or [s for s in self._sheets(item, table.sheet, table.heading)]
            if not sheets:
                raise FileError(f"`{item.path}` has no sheet called `{table.sheet}` that holds a table. Check the sheet's name, and that it isn't hidden")
        if not sheets:
            raise FileError(f"`{item.path}` holds no table. A sheet needs a row of headings, with its rows under them")
        chosen = sheets if len(sheets) == 1 else [s for s in sheets if FIRST_SHEET.fullmatch(s.name.strip())]
        if len(chosen) != 1:
            raise FileError(f"`{item.path}` has several sheets, and nothing says which one `{table.schema}.{table.name}` is. Name its `sheet` in the source's profile")
        sheet = chosen[0]
        columns = zip(*sheet.rows) if sheet.rows else [()] * len(sheet.columns)
        return pa.table({n: pa.array([v if v.strip() else None for v in c], pa.string()) for n, c in zip(sheet.columns, columns)}), sheet.places

    def _own(self, what: str, work):
        """Runs one file's reading, so that whatever goes wrong with it is that file's own error, and the rest of the
        folder is still read. What a library says can quote the file, so only its error's kind is kept. A file store
        that doesn't answer isn't the file's doing, and is said as it is."""
        still_going()
        try:
            return work()
        except (FileError, Unanswered):
            raise
        except OwnError as e:
            raise FileError(f"`{what}` can't be read: {e}") from None
        except Exception as e:
            raise FileError(f"`{what}` couldn't be read ({type(e).__name__}). Check Sepia may open it, and that it opens in the program that made it, then save it there again") from None

    def _load(self, table: Table, item) -> tuple[pa.Table, list[int] | None]:
        return self._own(item.path, lambda: self._read_as(table, item))

    def _read_as(self, table: Table, item) -> tuple[pa.Table, list[int] | None]:
        if table.format == "csv":
            return self._csv(table, item)
        if table.format in ("json", "jsonl"):
            return self._json(table, item)
        if table.format == "excel":
            return self._excel(table, item)
        return self._parquet(item), None

    # Columns and their types

    def _columns(self, table: Table) -> dict[str, pa.DataType]:
        """Each column's type: as declared, or as a Parquet file has it, or else found from its first rows."""
        key = (table.schema, table.name)
        if key in self._types:
            return self._types[key]
        names: list[str] = []
        native: dict[str, pa.DataType] = {}
        samples: dict[str, list] = {}
        seen = 0
        for item in table.files:
            read, _ = self._load(table, item)
            for name in read.column_names:
                if name in (n for n, _ in EXTRA):
                    continue
                if name not in names:
                    names.append(name)
                if table.format == "parquet":
                    native.setdefault(name, read.column(name).type)
                elif seen < INFER_ROWS:
                    samples.setdefault(name, []).append(read.column(name).slice(0, INFER_ROWS - seen))
            seen += read.num_rows
            if table.format == "parquet" or seen >= INFER_ROWS:
                if names:
                    break
        types = {}
        for name in names:
            if name in table.declared:
                types[name] = table.declared[name]
            elif name in native:
                types[name] = native[name]
            else:
                types[name] = _infer(pa.concat_arrays([c.combine_chunks() if isinstance(c, pa.ChunkedArray) else c for c in samples.get(name, [])] or [pa.array([], pa.string())]))
        # A declared column no file holds yet is still a column, so the table keeps its shape.
        for name, ty in table.declared.items():
            types.setdefault(name, ty)
        self._types[key] = types
        return types

    def check(self) -> dict:
        if self.store is not None:
            self.store.check()
        # A file counts once however many sheets it has, so checking a store's login fetches nothing.
        tables = self._declared_tables() if "tables" in self.profile else self._found()
        # Sepia only ever reads a folder, whatever the folder allows.
        return {"ok": True, "read_only": None, "tables": len(tables)}

    def discover(self) -> list[Entity]:
        out = []
        for table in self._tables():
            if not table.files:
                continue
            try:
                types = self._own(f"{table.schema}.{table.name}", lambda: self._columns(table))
            except FileError as e:
                # Listed without columns: reading it says what's wrong, and the rest of the folder still reads.
                self._broken[(table.schema, table.name)] = f"FileError: {e}"
                out.append(Entity(table.schema, table.name, [], list(table.key)))
                continue
            columns = [Column(n, NAMES.get(t, str(t)), n not in table.key) for n, t in types.items()]
            columns += [Column(n, NAMES[t], False) for n, t in EXTRA]
            out.append(Entity(table.schema, table.name, columns, list(table.key)))
        return out

    def read(self, schema: str, name: str, out: Path) -> int:
        table = self._table(schema, name)
        if not table.files:
            raise FileError(f"no file in the source's folder is one `{schema}.{name}` reads. Check the files are there, and the table's `files` in the source's profile")
        return self._write(table, out)

    def read_entity(self, entity: Entity, out: Path) -> int:
        table = self._table(entity.schema, entity.name)
        extra = {n for n, _ in EXTRA}
        given = {c.name: BY_NAME[c.type] for c in entity.columns if c.name not in extra and c.type in BY_NAME}
        if len(given) == len([c for c in entity.columns if c.name not in extra]):
            self._types[(table.schema, table.name)] = given
        return self._write(table, out)

    def sample(self, out_dir: Path, limit: int, only: set[str] | None = None) -> list[dict]:
        found = super().sample(out_dir, limit, only)
        for item in found:
            why = self._broken.get((item["schema"], item["name"]))
            if why:
                item["error"] = why
        return found

    def total(self, entity: Entity, rows: int) -> int | None:
        return self._totals.get((entity.schema, entity.name), super().total(entity, rows))

    def holds(self, schema: str, name: str, column: str, values: list[str]) -> list[str] | None:
        # A file has no index to look in, so its table is read once and kept for its other columns.
        if (schema, name) not in self._whole:
            limit, self.limit = self.limit, None
            try:
                with tempfile.TemporaryDirectory() as folder:
                    out = Path(folder) / "whole.parquet"
                    self.read(schema, name, out)
                    self._whole = {(schema, name): pq.read_table(out)}
            finally:
                self.limit = limit
        table = self._whole[(schema, name)]
        if column not in table.column_names:
            return None
        held = table.column(column)
        found = set(pc.cast(pc.unique(held), pa.string()).to_pylist())
        return [v for v in values if v in found]

    # Reading by what changed

    def read_changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> Changes:
        """Reads only the files that changed. When that was all of them the table is replaced, so a row somebody took
        out of a sheet goes."""
        self._reread = False
        found = super().read_changes(schema, name, out, track, cursor)
        return Changes(found.rows, found.cursor, whole=found.whole or self._reread, expired=found.expired)

    def _changed(self, table: Table) -> list:
        """The files to read: all of them, or for a read by what changed, those whose contents changed since the mark.
        The mark is the newest file's modified time and a digest of every file's contents, taken before reading, so a
        file that changes while this reads is read again next time."""
        if self.track is None:
            return table.files
        if self.track != CHANGED:
            raise FileError(f"a file source is read by what changed only by `{CHANGED}`, so set the binding's `incremental` column to it")
        stamps = {item.path: (item.modified(), item.digest()) for item in table.files}
        whole = hashlib.sha256()
        for path in sorted(stamps):
            whole.update(f"{path}\0{stamps[path][1]}\n".encode("utf-8"))
        newest = max((m for m, _ in stamps.values()), default=None)
        self.high_water = f"{newest.isoformat(timespec='microseconds')} {whole.hexdigest()}" if newest else None
        if not self.since:
            return table.files
        last_time, _, last_digest = self.since.partition(" ")
        if last_digest == whole.hexdigest():
            return []
        try:
            after = datetime.fromisoformat(last_time)
        except ValueError:
            self._reread = True
            return table.files
        newer = [item for item in table.files if stamps[item.path][0] > after]
        # Contents can change and keep an older modified time, such as when a file is copied with its times, and a
        # file can be deleted. Then every file is read again.
        self._reread = len(newer) in (0, len(table.files))
        return table.files if self._reread else newer

    def _write(self, table: Table, out: Path) -> int:
        types = self._columns(table)
        schema = pa.schema([pa.field(n, t) for n, t in types.items()] + [pa.field(n, t) for n, t in EXTRA])
        out.parent.mkdir(parents=True, exist_ok=True)
        rows = 0
        total = 0
        with pq.ParquetWriter(out, schema, compression="zstd") as writer:
            items = self._changed(table)
            if self.limit is not None and len(items) > SAMPLED_FILES:
                # Files from all over the list, which is by name and so often by date.
                chosen = [items[n * (len(items) - 1) // (SAMPLED_FILES - 1)] for n in range(SAMPLED_FILES)]
            else:
                chosen = items
            for item in chosen:
                read, places = self._load(table, item)
                fitted = self._own(item.path, lambda: self._fit(table, item, read, types, places))
                total += fitted.num_rows
                if self.limit is not None:
                    fitted = _spread(fitted, max(1, self.limit // len(chosen)))
                modified = item.modified()
                fitted = fitted.append_column(pa.field("_file", pa.string()), pa.array([item.path] * fitted.num_rows, pa.string()))
                fitted = fitted.append_column(pa.field(CHANGED, TIME), pa.array([modified] * fitted.num_rows, TIME))
                writer.write_table(fitted.select(schema.names).cast(schema))
                rows += fitted.num_rows
        # With more files than a sample reads, about as many rows in each as in those it read.
        self._totals[(table.schema, table.name)] = total if len(chosen) == len(items) else max(rows + 1, total * len(items) // len(chosen))
        return rows

    def _fit(self, table: Table, item, read: pa.Table, types: dict[str, pa.DataType], places: list[int] | None) -> pa.Table:
        """One file's rows in the table's columns and types. A value that doesn't fit stops the read, saying where."""
        missing = sorted(table.required - set(read.column_names))
        if missing:
            raise FileError(
                f"`{item.path}` has no column {', '.join(f'`{m}`' for m in missing)}, which `{table.schema}.{table.name}` has to hold. "
                "Check the file's header, or take the column out of the source's profile"
            )
        columns = []
        for name, ty in types.items():
            if name not in read.column_names:
                columns.append(pa.nulls(read.num_rows, ty))
                continue
            column = read.column(name).combine_chunks()
            if column.type == ty:
                columns.append(column)
                continue
            try:
                columns.append(_convert(column, ty))
            except _Misfit as misfit:
                raise FileError(f"`{item.path}` {self._where(table, item, misfit.row, places)}: the column `{name}` holds a value that isn't {_kind(ty)}. Fix the file, or give `{name}` another type in the source's profile, such as `{name}: string`") from None
        return pa.Table.from_arrays(columns, names=list(types))

    def _where(self, table: Table, item, row: int, places: list[int] | None) -> str:
        if table.format == "csv":
            return f"line {self._csv_line(table, item, row)}"
        if table.format == "jsonl" and places:
            return f"line {places[row]}"
        if table.format == "json":
            return f"record {row + 1}"
        if table.format == "excel" and places:
            return f"row {places[row]}"
        return f"row {row + 1}"

    def _csv_line(self, table: Table, item, row: int) -> int:
        """The line a CSV's row starts on, counting the header, since a quoted value can span lines."""
        data = self._text(table, item).decode("utf-8")
        first = data.split("\n", 1)[0].rstrip("\r")
        reader = csv.reader(io.StringIO(data, newline=""), delimiter=self._delimiter(table, first))
        start = 1
        for n, _ in enumerate(reader):
            if n == row + 1:
                return start
            start = reader.line_num + 1
        return start


# Values and types


class _Misfit(Exception):
    def __init__(self, row: int):
        self.row = row


def _as_text(value) -> str | None:
    """A JSON value as text, as a CSV would hold it. Nested values are kept as JSON."""
    if value is None:
        return None
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str):
        return value
    if isinstance(value, (int, float)):
        return json.dumps(value)
    return json.dumps(value, ensure_ascii=False)


def _native(column: pa.ChunkedArray) -> pa.Array:
    """A Parquet column in a type Sepia reads: plain UTC times in microseconds, and nested values as JSON text."""
    column = column.combine_chunks()
    ty = column.type
    if pa.types.is_dictionary(ty):
        column = column.dictionary_decode()
        ty = column.type
    if pa.types.is_timestamp(ty):
        if ty.tz is not None:
            column = pc.cast(column, pa.timestamp(ty.unit, "UTC")).cast(pa.timestamp(ty.unit))
        return pc.cast(column, TIME, safe=False)
    if pa.types.is_date(ty):
        return column.cast(pa.date32())
    if pa.types.is_large_string(ty) or pa.types.is_string_view(ty):
        return column.cast(pa.string())
    if pa.types.is_integer(ty):
        return column.cast(pa.int64())
    if pa.types.is_floating(ty) or pa.types.is_decimal(ty):
        return column.cast(pa.float64())
    if pa.types.is_boolean(ty) or pa.types.is_string(ty):
        return column
    return pa.array([_as_text(v) for v in column.to_pylist()], pa.string())


def _kind(ty: pa.DataType) -> str:
    return {pa.int64(): "a whole number", pa.float64(): "a number", pa.bool_(): "true or false", pa.date32(): "a date, YYYY-MM-DD", TIME: "a time, in ISO 8601"}.get(ty, "text")


def _one(text: str, ty: pa.DataType):
    """One value of text in a type, or a ValueError."""
    if ty == pa.int64():
        if not INTEGER.fullmatch(text):
            raise ValueError
        number = int(text)
        if not -(2**63) <= number < 2**63:
            raise ValueError
        return number
    if ty == pa.float64():
        if not DECIMAL.fullmatch(text):
            raise ValueError
        return float(text)
    if ty == pa.bool_():
        lowered = text.lower()
        if lowered in TRUE:
            return True
        if lowered in FALSE:
            return False
        raise ValueError
    if ty == pa.date32():
        if not (DAY.fullmatch(text) or MOMENT.fullmatch(text)):
            raise ValueError
        return date.fromisoformat(text[:10])
    if ty == TIME:
        if DAY.fullmatch(text):
            return datetime.fromisoformat(text)
        if not MOMENT.fullmatch(text):
            raise ValueError
        moment = datetime.fromisoformat(text.replace(" ", "T", 1))
        return moment.astimezone(timezone.utc).replace(tzinfo=None) if moment.tzinfo else moment
    raise ValueError


def _convert(column: pa.Array, ty: pa.DataType) -> pa.Array:
    """A column of text in a type. An empty value is no value. The first value that doesn't fit raises its row, and
    nothing about what it holds."""
    if ty == pa.string():
        return column.cast(pa.string()) if not pa.types.is_string(column.type) else column
    if not pa.types.is_string(column.type):
        try:
            return column.cast(ty)
        except (pa.ArrowException, ValueError):
            column = pa.array([_as_text(v) for v in column.to_pylist()], pa.string())
    out = []
    for row, text in enumerate(column.to_pylist()):
        if text is None or not text.strip():
            out.append(None)
            continue
        try:
            out.append(_one(text.strip(), ty))
        except (ValueError, OverflowError):
            raise _Misfit(row) from None
    return pa.array(out, ty)


def _infer(sample: pa.Array) -> pa.DataType:
    """The narrowest type every value in a sample of text fits, or text. A number with a leading zero or a `+`, such as a
    postcode or a phone number, stays text, and so does a whole number too big to hold."""
    values = [v.strip() for v in sample.to_pylist() if v is not None and v.strip()]
    if not values:
        return pa.string()
    if all(WHOLE.fullmatch(v) for v in values):
        return pa.int64() if all(-(2**63) <= int(v) < 2**63 for v in values) else pa.string()
    if all(NUMBER.fullmatch(v) for v in values):
        return pa.float64()
    if all(v.lower() in ("true", "false") for v in values):
        return pa.bool_()
    for ty, shape in ((pa.date32(), DAY), (TIME, MOMENT)):
        if all(shape.fullmatch(v) for v in values):
            try:
                for v in values:
                    _one(v, ty)
                return ty
            except (ValueError, OverflowError):
                return pa.string()
    return pa.string()
