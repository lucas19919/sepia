// A type's mark: a tile in the type's colour with a glyph, the same for a type everywhere. The glyph is the icon the
// model names for the type. Sepia's own types have their own. A type whose model names none, or one the app doesn't
// have, gets one from its shape as the catalog gives it, never from its name: what it's about stays the model's to say.

import { useMemo } from "react";
import {
  IconArrowsJoin2,
  IconBox,
  IconCalendarEvent,
  IconCheckbox,
  IconChartBar,
  IconChartDots3,
  IconClockHour4,
  IconFileText,
  IconFlag,
  IconGitPullRequest,
  IconMapPin,
  IconPlugConnected,
  IconReceipt,
  IconRefresh,
  IconRobot,
  IconTag,
  type Icon,
} from "@tabler/icons-react";
import type { Me, TypeInfo } from "../api";
import { useTypeColours } from "../pages/Graph";
import { iconNamed } from "../icons";

const OWN: Record<string, Icon> = {
  Decision: IconCheckbox,
  Signal: IconFlag,
  Agent: IconRobot,
  Source: IconPlugConnected,
  Sync: IconRefresh,
  Document: IconFileText,
  Board: IconChartBar,
  Investigation: IconChartDots3,
  ModelChange: IconGitPullRequest,
};

/** The glyph for a firm's type, from its shape. `pointedAt` is how many other types have a link to one of it. In order:
 * one that carries money is a receipt; one that happens at a moment is a clock; one with a place is a pin; one that
 * mostly joins two others is a join; one that spans days is a calendar; one that only names another is a tag; a long
 * entry that points at more others than point at it is a document; and any other is a thing. */
function shapeGlyph(type: TypeInfo, pointedAt: number): Icon {
  const props = type.members.filter((m) => m.kind === "property");
  const ones = type.members.filter((m) => m.kind === "link" && m.cardinality === "one");
  const count = (kind: string) => props.filter((p) => p.type === kind).length;
  if (count("money")) return IconReceipt;
  if (count("timestamp")) return IconClockHour4;
  if (count("place")) return IconMapPin;
  if (ones.length >= 2 && props.length <= 3 && pointedAt === 0) return IconArrowsJoin2;
  if (count("date") >= 2) return IconCalendarEvent;
  if (ones.length === 1 && props.length <= 2) return IconTag;
  if (ones.length >= 3 && props.length >= 8 && pointedAt < ones.length) return IconFileText;
  return IconBox;
}

/** Each type's glyph, by its name. */
export function useTypeGlyphs(me: Me): (type: string) => Icon {
  return useMemo(() => {
    const types = me.catalog.types;
    const pointed = new Map<string, number>();
    for (const type of types) {
      for (const m of type.members) {
        if (m.kind === "link" && m.cardinality === "one" && m.to && m.to !== type.name) pointed.set(m.to, (pointed.get(m.to) ?? 0) + 1);
      }
    }
    const glyphs = new Map(types.map((type) => [type.name, (type.builtin && OWN[type.name]) || iconNamed(type.icon) || shapeGlyph(type, pointed.get(type.name) ?? 0)]));
    return (name: string) => glyphs.get(name) ?? IconBox;
  }, [me]);
}

/** The tile itself. `size` is the tile's side in pixels; the glyph is about two thirds of it, and a multiple of 4px
 * smaller, so it sits an even number of pixels in and stays sharp at 1.5x. */
export function TypeIcon({ me, type, size = 20, colour }: { me: Me; type: string; size?: number; /** For a type that isn't in the live model yet. */ colour?: string }) {
  const glyphOf = useTypeGlyphs(me);
  const colourOf = useTypeColours(me);
  const Glyph = glyphOf(type);
  return (
    <span className="type-icon" style={{ ["--tile" as string]: colour ?? colourOf(type), width: size, height: size }} aria-hidden="true">
      <Glyph size={size - 4 * Math.round((size * 0.35) / 4)} stroke={2} />
    </span>
  );
}
