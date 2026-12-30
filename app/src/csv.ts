// One cell of an exported CSV file. A spreadsheet runs a cell that starts with `=`, `+`, `-` or `@` as a formula, and a
// tab or a carriage return can hide such a start. Such a cell gets a `'` in front, which spreadsheets read as "this is
// text". A plain number such as `-12.5` can't be a formula, so it's left as it is.

const RISKY_START = /^[=+\-@\t\r]/;
const PLAIN_NUMBER = /^[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?$/;

export function csvCell(text: string): string {
  const safe = RISKY_START.test(text) && !PLAIN_NUMBER.test(text) ? `'${text}` : text;
  return /[",\n\r]/.test(safe) ? `"${safe.replace(/"/g, '""')}"` : safe;
}
