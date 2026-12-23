// One cell of an exported CSV file. A spreadsheet runs a cell that starts with `=`, `+`, `-` or `@` as a formula, and
// one starting with a tab or a carriage return can hide such a start, so a record's value could run a formula on the
// computer of whoever opens the file. Such a cell gets a `'` in front, which spreadsheets read as "this is text". A
// plain number such as `-12.5` is left as it is, since it can't be a formula and should stay a number.

const RISKY_START = /^[=+\-@\t\r]/;
const PLAIN_NUMBER = /^[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?$/;

export function csvCell(text: string): string {
  const safe = RISKY_START.test(text) && !PLAIN_NUMBER.test(text) ? `'${text}` : text;
  return /[",\n\r]/.test(safe) ? `"${safe.replace(/"/g, '""')}"` : safe;
}
