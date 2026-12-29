"""Workbooks as tables, in a folder and in a file store: the headings are found, each sheet is a table, a change
somebody makes is read at the next read and a row they take out goes, and an error says which row and never what's in it.
"""

import importlib.util
import io
import os
import tempfile
import threading
import unittest
import zipfile
from datetime import date, datetime
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import pyarrow.parquet as pq

from sepia_connectors import base, office
from sepia_connectors.files import FileError, Files
from sepia_connectors.lake import LakeError

FAKES = Path(__file__).resolve().parents[2] / "tests" / "fakes"
SECRET = "Geheimteil-7731"


def _load(name: str):
    spec = importlib.util.spec_from_file_location(f"sheets_{name}", FAKES / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


workbook = _load("workbook").workbook


class Folder(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.out = self.root.parent / f"{self.root.name}.parquet"

    def put(self, name: str, *args, **kwargs):
        path = self.root / name
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(workbook(*args, **kwargs))

    def rows(self, table: str, source: Files | None = None) -> list[dict]:
        (source or Files(str(self.root))).read(*table.split("."), self.out)
        return [{k: v for k, v in row.items() if not k.startswith("_file")} for row in pq.read_table(self.out).to_pylist()]

    def tables(self) -> dict:
        return {f"{e.schema}.{e.name}": {c.name: c.type for c in e.columns if not c.name.startswith("_file")} for e in Files(str(self.root)).discover()}


class Sheets(Folder):
    def test_a_sheet_is_a_table_of_typed_columns_whatever_stands_above_its_headings(self):
        self.put("Price list.xlsx", {"Prices": [
            ["Price list 2026", None, None, None, None],
            ["Updated", date(2026, 12, 1)],
            [],
            ["Part no.", "Name", "Price\nper unit", "Valid from", "In stock", None],
            ["0042", "Bolt", 0.1 + 0.2, date(2026, 12, 1), True],
            ["0043", "Nut", 5, date(2026, 12, 2), False, "ask Kim"],
            [],
            ["0044", None, None, None, None],
        ]})
        self.assertEqual(self.tables(), {"files.price_list": {
            "Part no.": "string", "Name": "string", "Price per unit": "double", "Valid from": "date32[day]", "In stock": "bool", "column_6": "string",
        }})
        self.assertEqual(self.rows("files.price_list"), [
            {"Part no.": "0042", "Name": "Bolt", "Price per unit": 0.3, "Valid from": date(2026, 12, 1), "In stock": True, "column_6": None},
            {"Part no.": "0043", "Name": "Nut", "Price per unit": 5.0, "Valid from": date(2026, 12, 2), "In stock": False, "column_6": "ask Kim"},
            {"Part no.": "0044", "Name": None, "Price per unit": None, "Valid from": None, "In stock": None, "column_6": None},
        ])

    def test_each_visible_sheet_is_a_table_and_a_name_lasts_when_a_sheet_is_added(self):
        two = [["sku", "price"], ["P-1", 1]]
        self.put("prices.xlsx", {"Tabelle1": two})
        self.assertEqual(list(self.tables()), ["files.prices"])
        # Somebody adds sheets, one of them hidden and one only notes. The first keeps its name.
        self.put("prices.xlsx", {"Notes": [["Ask Kim before changing"], ["Really"]], "Old": [["sku", "price"], [SECRET, 9]], "Tabelle1": two, "Spare parts": [["sku", "price"], ["S-1", 2]]}, hidden=["Old"])
        self.assertEqual(list(self.tables()), ["files.prices", "files.prices_spare_parts"])
        self.assertEqual(self.rows("files.prices"), [{"sku": "P-1", "price": 1}])
        self.assertEqual(self.rows("files.prices_spare_parts"), [{"sku": "S-1", "price": 2}])
        # When one goes, the other is still read by the name it had.
        self.put("prices.xlsx", {"Spare parts": [["sku", "price"], ["S-1", 3]]})
        self.assertEqual(self.rows("files.prices_spare_parts"), [{"sku": "S-1", "price": 3}])
        # Sepia never guesses which sheet is meant.
        self.put("prices.xlsx", {"North": two, "South": two})
        with self.assertRaisesRegex(FileError, "several sheets now.*files.prices_north, files.prices_south"):
            self.rows("files.prices")
        with self.assertRaisesRegex(FileError, "no sheet that's files.prices_spare_parts any more"):
            self.rows("files.prices_spare_parts")

    def test_a_table_made_in_excel_is_read_without_its_totals_and_a_merged_cell_is_on_each_row(self):
        self.put("hours.xlsx", {"Hours": [
            ["Team", "Who", "Hours", "Note"],
            ["North", "Ada", 7.5, None],
            [None, "Bo", 6, None],
            ["South", "Cy", 8, None],
            ["Total", None, 21.5, None],
            ["Typed under the table", None, None, "x"],
        ]}, merged={"Hours": ["A2:A3", "A1:A1"]}, tables={"Hours": ("A1:C5", True)})
        self.assertEqual(self.rows("files.hours"), [{"Team": "North", "Who": "Ada", "Hours": 7.5}, {"Team": "North", "Who": "Bo", "Hours": 6.0}, {"Team": "South", "Who": "Cy", "Hours": 8.0}])

    def test_a_value_that_doesnt_fit_says_its_row_and_never_what_it_is(self):
        self.put("prices.xlsx", {"Prices": [["Prices"], [], ["sku", "price"], ["P-1", 1], [], ["P-2", SECRET]]})
        profile = {"files": {"tables": {"files.prices": {"files": "prices.xlsx", "columns": {"price": "decimal"}}}}}
        with self.assertRaises(FileError) as caught:
            self.rows("files.prices", Files(str(self.root), profile))
        self.assertIn("`prices.xlsx` row 6: the column `price` holds a value that isn't a number", str(caught.exception))
        self.assertNotIn(SECRET, str(caught.exception))
        # A damaged workbook is listed, says what's wrong when it's read, and doesn't hide the rest.
        (self.root / "broken.xlsx").write_bytes(b"PK\x03\x04" + SECRET.encode())
        self.put("empty.xlsx", {"Sheet1": []})
        found = {i["name"]: i for i in Files(str(self.root)).sample(self.root.parent / f"{self.root.name}-sample", 10)}
        self.assertIn("damaged", found["broken"]["error"])
        self.assertIn("holds no table", found["empty"]["error"])
        self.assertEqual(found["prices"]["rows"], 2)
        self.assertNotIn(SECRET, str(found))

    def test_a_workbook_that_reaches_too_far_is_refused_and_a_wide_one_isnt(self):
        """A cell far to the right costs a few bytes in the file and hundreds of empty cells here."""
        far = [["sku", "price"], *([f"P-{n}", n, *[None] * 480, "x"] for n in range(20))]
        self.put("far.xlsx", {"Prices": far})
        # A sheet whose rows are short, but whose columns are many once they're a table.
        self.put("steps.xlsx", {"Prices": [[None] * n + [f"v{n}"] for n in range(100)]})
        self.put("merged.xlsx", {"Prices": [["sku", "price"], ["P-1", 1]]}, merged={"Prices": ["A2:A9000"]})
        self.put("prices.xlsx", {"Prices": [["sku", "price"], ["P-1", 1]]})
        with mock.patch.object(office, "MOST_CELLS", 8000):
            found = {i["name"]: i for i in Files(str(self.root)).sample(self.root.parent / f"{self.root.name}-sample", 10)}
            for name in ("far", "steps", "merged"):
                self.assertIn("reach over more than 8,000 cells", found[name].get("error", ""), name)
            self.assertEqual(found["prices"]["rows"], 1)
        self.assertEqual(len(self.rows("files.far")), 20)

    def test_a_number_int_doesnt_take_is_no_number(self):
        """`"²".isdigit()` is true, and a workbook can say so where a row, a style or a string's number goes."""
        def told(book: bytes) -> bytes:
            out = io.BytesIO()
            with zipfile.ZipFile(io.BytesIO(book)) as old, zipfile.ZipFile(out, "w") as new:
                for name in old.namelist():
                    text = old.read(name).decode("utf-8")
                    text = text.replace('<row r="2">', '<row r="\u00b2">').replace('<c r="B2">', '<c r="B2" s="\u00b2">').replace('numFmtId="22"', 'numFmtId="\u00b2"')
                    new.writestr(name, text.replace('<c r="C2" t="s"><v>3</v>', '<c r="C2" t="s"><v>\u00b2</v>'))
            return out.getvalue()

        (self.root / "prices.xlsx").write_bytes(told(workbook({"Prices": [["sku", "price", "note"], [1, 5, "x"], [2, 6, "y"]]})))
        self.assertEqual(self.rows("files.prices"), [{"sku": 1, "price": 5, "note": None}, {"sku": 2, "price": 6, "note": "y"}])

    def test_an_error_nobody_foresaw_is_its_own_files_and_the_rest_is_still_read(self):
        self.put("prices.xlsx", {"Prices": [["sku", "price"], ["P-1", 1]]})
        self.put("odd.xlsx", {"Prices": [["sku", "price"], ["P-9", 9]]})
        (self.root / "orders.csv").write_text("id,state\n1,new\n", encoding="utf-8")
        (self.root / "strange.csv").write_text("id,strange\n1,new\n", encoding="utf-8")
        sheets_of, unique_names = office.sheets_of, office.unique_names
        odd = (self.root / "odd.xlsx").read_bytes()

        def fails_on_one(data, *args):
            if data == odd:
                raise IndexError(SECRET)
            return sheets_of(data, *args)

        def fails_on_a_heading(names, *args):
            if "strange" in names:
                raise KeyError(SECRET)
            return unique_names(names, *args)

        with mock.patch.object(office, "sheets_of", fails_on_one), mock.patch.object(office, "unique_names", fails_on_a_heading):
            tables = self.tables()
            self.assertEqual({name for name, columns in tables.items() if columns}, {"files.prices", "files.orders"})
            found = {i["name"]: i for i in Files(str(self.root)).sample(self.root.parent / f"{self.root.name}-sample", 10)}
            self.assertIn("FileError: `odd.xlsx` couldn't be read (IndexError)", found["odd"]["error"])
            self.assertIn("FileError: `strange.csv` couldn't be read (KeyError)", found["strange"]["error"])
            self.assertEqual((found["prices"]["rows"], found["orders"]["rows"]), (1, 1))
            self.assertNotIn(SECRET, str(found))
            with self.assertRaisesRegex(FileError, "odd.xlsx"):
                self.rows("files.odd")

    def test_a_long_table_is_sampled_from_all_over_and_looked_up_whole(self):
        (self.root / "orders.csv").write_text("id,state\n" + "".join(f"{i},{'new' if i > 990 else 'old'}\n" for i in range(1, 1001)), encoding="utf-8")
        for month in range(30):
            (self.root / f"month-{month:02}.csv").write_text(f"month,sum\n{month},{month * 3}\n", encoding="utf-8")
        months = {"files": {"tables": {"files.months": {"files": "month-*.csv"}, "files.orders": {"files": "orders.csv"}}}}
        reader = Files(str(self.root), months)
        found = {e["name"]: e for e in reader.sample(self.root.parent / f"{self.root.name}-sample", 40)}
        self.assertEqual((found["orders"]["rows"], found["orders"]["total"]), (40, 1000))
        rows = pq.read_table(found["orders"]["file"]).to_pylist()
        self.assertEqual((rows[0]["id"], rows[-1]["id"], rows[-1]["state"]), (1, 1000, "new"))
        read = [r["month"] for r in pq.read_table(found["months"]["file"]).to_pylist()]
        self.assertEqual((read[0], read[-1], len(read), found["months"]["total"]), (0, 29, 20, 30))
        self.assertEqual(reader.holds("files", "orders", "id", ["7", "998", "1001"]), ["7", "998"])

    def test_a_profile_names_the_sheet_and_the_row_of_its_headings_over_many_files(self):
        for week, price in ((50, 1), (51, 2)):
            self.put(f"weekly/week-{week}.xlsx", {"Summary": [["a", "b"], [1, 2]], "Prices": [["sku", "sku", "price"], ["Code", "Text", "Euro"], ["P-1", "Bolt", price]]})
        profile = {"files": {"tables": {"prices.weekly": {"files": "weekly/*.xlsx", "sheet": "Prices", "header": 2, "key": "Code"}}}}
        self.assertEqual(self.rows("prices.weekly", Files(str(self.root), profile)), [{"Code": "P-1", "Text": "Bolt", "Euro": 1}, {"Code": "P-1", "Text": "Bolt", "Euro": 2}])
        for wrong, says in (({"sheet": "Prizes"}, "no sheet called `Prizes`"), ({}, "nothing says which one"), ({"sheet": "Prices", "header": "two"}, "the number of the row")):
            with self.subTest(wrong=wrong), self.assertRaisesRegex(FileError, says):
                self.rows("prices.weekly", Files(str(self.root), {"files": {"tables": {"prices.weekly": {"files": "weekly/*.xlsx", **wrong}}}}))

    def test_a_row_taken_out_of_a_sheet_goes_at_the_next_read_of_what_changed(self):
        self.put("prices.xlsx", {"Sheet1": [["sku", "price"], ["P-1", 1], ["P-2", 2]]})
        read = lambda cursor: Files(str(self.root)).read_changes("files", "prices", self.out, "_file_modified", cursor)  # noqa: E731
        first = read(None)
        self.assertEqual((first.rows, first.whole), (2, True))
        self.assertEqual((read(first.cursor).rows, read(first.cursor).whole), (0, False))
        self.put("prices.xlsx", {"Sheet1": [["sku", "price"], ["P-1", 1.5]]})
        second = read(first.cursor)
        self.assertEqual((second.rows, second.whole), (1, True))


class InAStore(Folder):
    @classmethod
    def setUpClass(cls):
        cls.patch = mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"})
        cls.patch.start()
        cls.mods, cls.ports, cls.servers = {}, {}, []
        for name in ("gdrive", "onedrive"):
            cls.mods[name] = _load(name)
            server = ThreadingHTTPServer(("127.0.0.1", 0), cls.mods[name].Handler)
            threading.Thread(target=server.serve_forever, daemon=True).start()
            cls.servers.append(server)
            cls.ports[name] = server.server_address[1]

    @classmethod
    def tearDownClass(cls):
        for server in cls.servers:
            server.shutdown()
            server.server_close()
        cls.patch.stop()

    def test_google_sheets_in_a_folder_are_tables_and_only_a_changed_one_is_fetched_again(self):
        drive = self.mods["gdrive"]
        drive.reset()
        lists, private = drive.add_folder("Lists"), drive.add_folder("Private")
        north = drive.add_folder("North", lists)
        sheet = drive.add_file("Prices v1.5", workbook({"Sheet1": [["sku", "price"], ["P-1", 1]]}), lists, drive.SHEET_MIME)
        drive.add_file("stock.csv", b"sku,count\nP-1,4\n", north, "text/csv")
        drive.add_file("deeper.csv", b"a,b\n1,2\n", drive.add_folder("deep", north), "text/csv")
        drive.add_file("salaries.xlsx", workbook({"Sheet1": [["who", "pay"], [SECRET, 1]]}), private)
        login = f"http://127.0.0.1:{self.ports['gdrive']}/drive/v3?backend=google_drive&access_token={drive.TOKEN}&folder={lists}"
        checked = Files(login).check()
        self.assertEqual((checked["ok"], checked["tables"], drive.fetched), (True, 2, []))
        self.assertEqual([f"{e.schema}.{e.name}" for e in Files(login).discover()], ["north.stock", "files.prices_v1_5"])
        self.assertEqual(self.rows("files.prices_v1_5", Files(login)), [{"sku": "P-1", "price": 1}])
        self.assertNotIn(SECRET, str(Files(login).sample(self.root / "sample", 10)))
        with self.assertRaises(FileError):
            Files(login).read("files", "salaries", self.out)

        read = lambda cursor: Files(login).read_changes("files", "prices_v1_5", self.out, "_file_modified", cursor)  # noqa: E731
        first = read(None)
        drive.change(sheet, workbook({"Sheet1": [["sku", "price"], ["P-1", 1], ["P-2", 2]]}))
        second = read(first.cursor)
        self.assertEqual((second.rows, second.whole), (2, True))
        self.assertEqual((read(second.cursor).rows, read(second.cursor).whole), (0, False))

        bad = login.replace(drive.TOKEN, "wrong-token-991")
        with self.assertRaises(LakeError) as caught:
            Files(bad).check()
        self.assertNotIn("wrong-token-991", str(caught.exception))

    def test_google_drive_signs_in_again_when_its_token_runs_out(self):
        drive = self.mods["gdrive"]
        drive.reset()
        base._ACCESS.clear()
        lists = drive.add_folder("Lists")
        drive.add_file("stock.csv", b"sku,count\nP-1,4\n", lists, "text/csv")
        login = f"http://127.0.0.1:{self.ports['gdrive']}/drive/v3?backend=google_drive&refresh_token={drive.REFRESH}&client_id={drive.CLIENT[0]}&client_secret={drive.CLIENT[1]}&folder={lists}"
        reader = Files(login)
        self.assertEqual(self.rows("files.stock", reader), [{"sku": "P-1", "count": 4}])
        self.assertEqual(drive.desk.exchanges, 1)
        # An hour into a long read, Google refuses the token. The same reader gets a new one and goes on.
        drive.desk.expire_access()
        self.assertEqual(reader.check()["tables"], 1)
        self.assertEqual(drive.desk.exchanges, 2)
        base._ACCESS.clear()
        with self.assertRaises(LakeError) as caught:
            Files(login.replace(drive.REFRESH, "stale-refresh-771")).check()
        self.assertIn("Sign in again", str(caught.exception))
        for secret in ("stale-refresh-771", drive.CLIENT[1]):
            self.assertNotIn(secret, str(caught.exception))

    def test_excel_in_onedrive_is_read_with_a_login_thats_renewed_and_a_profile_reads_across_folders(self):
        drive = self.mods["onedrive"]
        drive.reset()
        base._ACCESS.clear()
        base._ROTATED.clear()
        drive.put_file("Lists/2026/prices.xlsx", workbook({"Tabelle1": [["sku", "price"], ["P-1", 1]]}))
        drive.put_file("Lists/2025/prices.xlsx", workbook({"Tabelle1": [["sku", "price"], ["P-0", 0]]}))
        drive.put_file("Private/pay.xlsx", workbook({"Tabelle1": [["who", "pay"], [SECRET, 1]]}))
        login = f"http://127.0.0.1:{self.ports['onedrive']}/v1.0?backend=onedrive&refresh_token={drive.REFRESH}&client_id={drive.CLIENT[0]}&client_secret={drive.CLIENT[1]}&folder=Lists"
        profile = {"files": {"tables": {"files.prices": {"files": "**/prices.xlsx"}, "files.none": {"files": "../Private/*.xlsx"}}}}
        with self.assertRaisesRegex(FileError, "outside the source's folder"):
            Files(login, profile).discover()
        del profile["files"]["tables"]["files.none"]
        base._ACCESS.clear()
        drive.desk.rotate = True
        self.assertEqual(self.rows("files.prices", Files(login, profile)), [{"sku": "P-0", "price": 0}, {"sku": "P-1", "price": 1}])
        # Microsoft rotates the refresh token, and the worker is handed the new one to seal.
        self.assertTrue((base.rotated() or "").startswith("rotated-refresh-"))
        self.assertEqual([f"{e.schema}.{e.name}" for e in Files(login.replace(drive.REFRESH, drive.desk.refresh)).discover()], ["t_2025.prices", "t_2026.prices"])


if __name__ == "__main__":
    unittest.main()
