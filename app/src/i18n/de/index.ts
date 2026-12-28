// Every area's German, merged into one catalogue. A new area's file is added here.

import analyse from "./analyse";
import backups from "./backups";
import apps from "./apps";
import build from "./build";
import common from "./common";
import decisions from "./decisions";
import erasure from "./erasure";
import facts from "./facts";
import explore from "./explore";
import frame from "./frame";
import investigate from "./investigate";
import language from "./language";
import email from "./email";
import mail from "./mail";
import parts from "./parts";
import pdfs from "./pdfs";
import outside from "./public";
import settings from "./settings";
import setup from "./setup";

export const AREAS: Record<string, Record<string, string>> = { common, frame, language, decisions, explore, investigate, analyse, build, settings, apps, outside, setup, parts, pdfs, erasure, facts, backups, mail, email };

/** All of them, as `t()` looks them up. */
export const GERMAN: Record<string, string> = Object.assign({}, ...Object.values(AREAS));
