// Who a Reply all goes to: the thread's other people, never the firm's own addresses or whoever the reply goes to.

import { describe, expect, it } from "vitest";
import { addresses, ownAddresses, plain, replyAllCc } from "./threads";

const jana = { direction: "in", from: "jana@becker.example", to: ["info@firm.example", "tom@becker.example"], cc: ["tom@becker.example"] };

describe("a thread's addresses", () => {
  it("reads lists, text and an outsider's words", () => {
    expect(addresses(["a@x.example", { untrusted_text: "b@x.example" }])).toEqual(["a@x.example", "b@x.example"]);
    expect(addresses("a@x.example, b@x.example")).toEqual(["a@x.example", "b@x.example"]);
    expect(addresses({ withheld: true })).toEqual([]);
    expect(plain({ untrusted_text: "Hi" })).toBe("Hi");
  });

  it("knows the firm by its mailbox, by who sent its messages, or by where every message went", () => {
    expect([...ownAddresses("info@firm.example", [jana])]).toEqual(["info@firm.example"]);
    expect([...ownAddresses("", [jana, { direction: "out", from: "Tom@Firm.example" }])]).toEqual(["tom@firm.example"]);
    expect([...ownAddresses("", [jana])]).toEqual(["info@firm.example"]);
  });

  it("puts the thread's other people in Reply all's CC, and never the firm or the correspondent", () => {
    expect(replyAllCc([jana], ownAddresses("", [jana]), "jana@becker.example")).toBe("tom@becker.example");
    const more = { ...jana, to: ["info@firm.example", "anna@firm.example", "ben@becker.example"], cc: ["Tom@Becker.example"] };
    expect(replyAllCc([more], new Set(["info@firm.example"]), "jana@becker.example")).toBe("anna@firm.example, ben@becker.example, tom@becker.example");
    expect(replyAllCc([], new Set(), "jana@becker.example")).toBe("");
  });
});
