// Standardized numbered-step drawer for setups and installs (Connect, Channels, Apps, Mail, Backups).

import type { ReactNode } from "react";
import { IconCheck } from "@tabler/icons-react";
import { Drawer } from "./Drawer";

export type StepItem = {
  title: ReactNode;
  done?: boolean;
  summary?: ReactNode;
  body?: ReactNode;
};

export function StepSheet({ open = true, onClose, title, eyebrow, actions, footer, dataSheet, steps, children }: {
  open?: boolean;
  onClose: () => void;
  title: ReactNode;
  eyebrow?: ReactNode;
  actions?: ReactNode;
  footer?: ReactNode;
  dataSheet?: string;
  steps: StepItem[];
  children?: ReactNode;
}) {
  const active = steps.findIndex((s) => !s.done);
  return (
    <Drawer open={open} onClose={onClose} title={title} eyebrow={eyebrow} actions={actions} footer={footer} dataSheet={dataSheet}>
      {children}
      <ol className="ui-steps">
        {steps.map((step, i) => {
          const current = i === active;
          return (
            <li key={i} className={`ui-step${step.done ? " done" : current ? " active" : ""}`}>
              <div className="ui-step-head">
                <span className="ui-step-num" aria-hidden="true">
                  {step.done ? <IconCheck size={14} /> : i + 1}
                </span>
                <span className="ui-step-title">{step.title}</span>
                {step.done && step.summary ? <span className="meta ml-auto">{step.summary}</span> : null}
              </div>
              {current && step.body ? <div className="ui-step-body">{step.body}</div> : null}
            </li>
          );
        })}
      </ol>
    </Drawer>
  );
}
