import { expect, test } from "bun:test";
import { filesIn, sorted } from "./files";

type Entry = { name: string; isFile: boolean; isDirectory: boolean };

const fileEntry = (name: string) => ({ name, isFile: true, isDirectory: false, file: (done: (f: File) => void) => done(new File(["x"], name)) });

/** A folder that gives its files two at a time, as a browser gives them some at a time. */
const folder = (name: string, inside: Entry[]) => ({
  name,
  isFile: false,
  isDirectory: true,
  createReader: () => {
    const left = [...inside];
    return { readEntries: (done: (some: Entry[]) => void) => done(left.splice(0, 2)) };
  },
});

const drop = (...entries: Entry[]) => ({ files: [], items: entries.map((entry) => ({ webkitGetAsEntry: () => entry })) }) as unknown as DataTransfer;

test("a dropped folder gives every file in it and in the folders inside, without the computer's own", async () => {
  const files = await filesIn(drop(fileEntry("a.pdf"), folder("2026", [fileEntry("b.docx"), fileEntry(".DS_Store"), fileEntry("~$b.docx"), folder("May", [fileEntry("c.txt")]), fileEntry("Thumbs.db")])));
  expect(files.map((f) => f.name).sort()).toEqual(["a.pdf", "b.docx", "c.txt"]);
});

test("a folder with too many files says to connect it", async () => {
  const many = Array.from({ length: 201 }, (_, i) => fileEntry(`${i}.pdf`));
  await expect(filesIn(drop(folder("all", many)))).rejects.toThrow("200 files");
});

test("a text file is a table only when its lines have the same columns", async () => {
  const file = (name: string, said: string) => new File([said], name);
  const given = await sorted([
    file("a.csv", "x"),
    file("b.xlsm", "x"),
    file("tabs.txt", "part\tcount\nbolt\t12"),
    file("note.txt", "Dear Ms Kaiser, thank you.\nWe will call, or write."),
    file("one.txt", "a;b;c"),
    file("c.docx", "x"),
  ]);
  expect(given.sheets.map((f) => f.name)).toEqual(["a.csv", "b.xlsm", "tabs.txt"]);
  expect(given.documents.map((f) => f.name)).toEqual(["note.txt", "one.txt", "c.docx"]);
});
