import { expect, test } from "vitest";
import { roomToGrow } from "./graphlayout";

const card = (x: number, y: number) => ({ x, y, w: 50, h: 20 });

test("cards grow until the closest two would touch, side by side or one above the other", () => {
  expect(roomToGrow([card(0, 0), card(208, 0)])).toBe(2);
  expect(roomToGrow([card(0, 0), card(208, 0), card(0, 66)])).toBe(1.5);
  expect(roomToGrow([card(0, 0), card(10, 132)])).toBe(3);
});

test("cards that overlap already are drawn at their own size, and one alone has all the room", () => {
  expect(roomToGrow([card(0, 0), card(10, 10)])).toBe(1);
  expect(roomToGrow([card(0, 0)])).toBe(Infinity);
});
