// Files the person picked or dropped: what was in a dropped folder, which are tables, and each as Sepia's calls take it.

import { t } from "./i18n";

/** The most files taken at once. A larger folder is better connected as a source. */
const MOST_AT_ONCE = 200;

/** What a computer keeps in a folder for itself, and the copy Office makes of an open file. */
const ITS_OWN = /^(\.|~\$)|^(thumbs\.db|desktop\.ini)$/i;

const entriesOf = (reader: FileSystemDirectoryReader) => new Promise<FileSystemEntry[]>((resolve, reject) => reader.readEntries(resolve, reject));
const fileOf = (entry: FileSystemFileEntry) => new Promise<File>((resolve, reject) => entry.file(resolve, reject));

/** Every file dropped, with those in dropped folders and the folders inside them. */
export async function filesIn(data: DataTransfer): Promise<File[]> {
  // What was dropped can only be asked for while the drop is handled, so all of it is before the first wait.
  const plain = Array.from(data.files);
  const entries = Array.from(data.items).map((item) => item.webkitGetAsEntry()).filter((entry) => entry !== null);
  if (!entries.some((entry) => entry.isDirectory)) return atMost(plain);
  const files: File[] = [];
  const waiting = [...entries];
  for (let entry = waiting.shift(); entry && files.length <= MOST_AT_ONCE; entry = waiting.shift()) {
    if (ITS_OWN.test(entry.name)) continue;
    if (entry.isFile) files.push(await fileOf(entry as FileSystemFileEntry));
    else {
      // A folder gives its files some at a time, until it gives none.
      const reader = (entry as FileSystemDirectoryEntry).createReader();
      for (let some = await entriesOf(reader); some.length; some = await entriesOf(reader)) waiting.push(...some);
    }
  }
  return atMost(files);
}

function atMost(files: File[]): File[] {
  if (files.length <= MOST_AT_ONCE) return files;
  throw new Error(t("That's more than {n} files. Connect the folder as a source in Build, Data, or drop part of it.", { n: MOST_AT_ONCE }));
}

/** Whether a file is a table: a spreadsheet, or a text file whose first lines all have the same columns. */
async function isTable(file: File): Promise<boolean> {
  if (/\.(csv|tsv|xlsx|xlsm)$/i.test(file.name)) return true;
  if (!/\.txt$/i.test(file.name)) return false;
  const lines = (await file.slice(0, 4000).text()).split(/\r?\n/);
  // The last line may have been cut short.
  if (file.size > 4000) lines.pop();
  const first = lines.filter((l) => l.trim()).slice(0, 5);
  const columns = (split: string) => first.map((l) => l.split(split).length);
  return first.length > 1 && [["\t", 2], [";", 2], ["|", 2], [",", 3]].some(([split, least]) => columns(split as string).every((n, _, all) => n === all[0] && n >= (least as number)));
}

/** What was given, as tables, which become rows, and documents, which are read. */
export async function sorted(files: File[]): Promise<{ documents: File[]; sheets: File[] }> {
  const table = await Promise.all(files.map(isTable));
  return { documents: files.filter((_, i) => !table[i]), sheets: files.filter((_, i) => table[i]) };
}

export function asBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const raw = typeof reader.result === "string" ? reader.result : "";
      resolve(raw.slice(raw.indexOf(",") + 1));
    };
    reader.onerror = () => reject(new Error(t("That file couldn't be read.")));
    reader.readAsDataURL(file);
  });
}
