// The guide: a few plain paragraphs on Sepia's four places to work, linked from setup's welcome and from the
// account menu. Nothing on it is read from the workspace.

import { IconBuildingFactory2, IconChecklist, IconLayoutGrid, IconSparkles } from "@tabler/icons-react";
import { k, t } from "../i18n";
import { Link } from "../router";
import { PageHead } from "../ui";

const PARTS = [
  {
    id: "build",
    Icon: IconBuildingFactory2,
    title: k("Build"),
    href: "/build",
    text: k("Where your data comes in and your model is kept. Connect a system or drop a spreadsheet, and Sepia drafts the types it holds. Every change to the model waits there until someone reviews it, and nothing goes live before."),
  },
  {
    id: "ask",
    Icon: IconSparkles,
    title: k("Ask"),
    text: k("Ask anything about your data, from any page, with Ask at the top or Ctrl J. Answers say which records they came from, and only use what you may see."),
  },
  {
    id: "apps",
    Icon: IconLayoutGrid,
    title: k("Apps"),
    href: "/build/apps",
    text: k("Ready-made ways of working, such as billing or a CRM, installed from Build's Apps. Each one brings its types, its screens and the actions people take in it."),
  },
  {
    id: "decisions",
    Icon: IconChecklist,
    title: k("Decisions"),
    href: "/decisions",
    text: k("Everything waiting for a person: an approval, a data problem with its fix drafted, a signal a rule raised. Decide it there, and it's on the record."),
  },
];

export function Guide() {
  return (
    <div className="page guide">
      <PageHead title={t("Guide")} />
      {PARTS.map(({ id, Icon, title, href, text }) => (
        <section key={id} className="guide-part" data-guide={id}>
          <span className="glyph"><Icon size={18} aria-hidden="true" /></span>
          <div>
            <h2 className="h2">{href ? <Link href={href}>{t(title)}</Link> : t(title)}</h2>
            <p>{t(text)}</p>
          </div>
        </section>
      ))}
    </div>
  );
}
