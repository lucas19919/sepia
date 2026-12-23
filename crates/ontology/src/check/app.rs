//! The rules for what language `0.2` adds (spec sections 8, 10, 13 and 14): what an app means, said on its actions
//! (`delay_seconds`, `freeze`, `sequence`, `render`, `archive_to`, `delete` and `public`), the standard interfaces,
//! the capabilities a file needs, and a source's level floor. A `0.1` file has none of these and compiles as it always
//! did, so older published versions and rollbacks keep working.

use super::*;
use crate::load::standard;

/// How long a run may wait before it goes ahead: long enough to stop it, and no longer than a day, since what it does
/// was worked out when it was asked for.
pub const SHORTEST_DELAY: i64 = 10;
pub const LONGEST_DELAY: i64 = 86_400;
/// The e-invoices a rendered document can carry: Factur-X (ZUGFeRD) at the EN 16931 profile.
pub const EINVOICE_PROFILES: [&str; 1] = ["facturx-en16931"];
/// The most fields a request form may ask for.
pub const MOST_FIELDS: usize = 12;
/// The kinds of public page.
const PUBLIC_KINDS: [&str; 2] = ["sign", "request"];

/// A template's file name: lower-case letters, digits, dashes and underscores, then `.html`, `.xml`, `.csv` or `.txt`.
pub fn is_a_template_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    !stem.is_empty()
        && stem.len() <= 60
        && stem.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && ["html", "xml", "csv", "txt"].contains(&ext)
}

/// What's wrong with a sequence's pattern, such as `RE-{YYYY}-{0000}`, if anything: it fills in `{YYYY}`, `{YY}` and
/// `{MM}`, has one counter written as zeros, and makes short numbers without a slash or a control character.
pub fn pattern_problem(pattern: &str) -> Option<String> {
    let mut rest = pattern;
    let mut counters = 0;
    let mut fixed = 0;
    while let Some(open) = rest.find('{') {
        fixed += rest[..open].chars().count();
        let Some(close) = rest[open..].find('}') else {
            return Some(format!("`{pattern}` opens a `{{` it doesn't close."));
        };
        match &rest[open + 1..open + close] {
            "YYYY" => fixed += 4,
            "YY" | "MM" => fixed += 2,
            zeros if !zeros.is_empty() && zeros.len() <= 12 && zeros.chars().all(|c| c == '0') => counters += 1,
            other => return Some(format!("`{pattern}` has `{{{other}}}`, which isn't filled in. Use {{YYYY}}, {{YY}}, {{MM}} and one counter such as {{0000}}.")),
        }
        rest = &rest[open + close + 1..];
    }
    fixed += rest.chars().count();
    match counters {
        0 => Some(format!("`{pattern}` has no counter, so every number would be the same. Add one, such as `{{0000}}`.")),
        1 if fixed > 60 || pattern.chars().any(|c| c.is_control() || c == '/' || c == '\\') => {
            Some(format!("`{pattern}` makes numbers with a slash, a control character or more than 60 characters. Keep it short, with letters, digits and dashes."))
        }
        1 => None,
        _ => Some(format!("`{pattern}` has two counters. Give it one, such as `{{0000}}`.")),
    }
}

impl<'a> Checker<'a> {
    /// An interface by name: the file's own, or in `0.2` a standard one.
    pub fn interface_named(&self, name: &str) -> Option<&Interface> {
        self.ont.interfaces.get(name).or_else(|| if self.ont.is_0_2() { standard().0.get(name) } else { None })
    }

    /// A capability by name: one the file declares, or a standard one.
    pub fn capability_named(&self, name: &str) -> Option<&Capability> {
        self.ont.capabilities.get(name).or_else(|| standard().1.get(name))
    }

    fn capability_names(&self) -> Vec<String> {
        self.ont.capabilities.keys().chain(standard().1.keys()).cloned().collect()
    }

    /// A `0.1` file can't use what `0.2` adds, so one written for `0.1` compiles exactly as it did.
    pub(super) fn version_gate(&self) {
        if self.ont.is_0_2() {
            return;
        }
        let gate = |path: &str, what: &str| {
            self.error(
                "needs_0_2",
                path,
                format!("{what} came with language 0.2, and this file says `language: \"{}\"`.", self.ont.language),
                "Write `language: \"0.2\"` at the top. A 0.1 file compiles as it always did, so leave it at 0.1 if it shouldn't use this.",
            )
        };
        if !self.ont.capabilities.is_empty() {
            gate("capabilities", "Declaring capabilities");
        }
        if !self.ont.needs_capability.is_empty() {
            gate("needs_capability", "`needs_capability`");
        }
        if !self.ont.optional_capability.is_empty() {
            gate("optional_capability", "`optional_capability`");
        }
        for (ty, t) in &self.ont.object_types {
            if t.icon.is_some() {
                gate(&format!("object_types.{ty}.icon"), "A type's `icon`");
            }
            for (name, a) in &t.actions {
                let at = format!("object_types.{ty}.actions.{name}");
                for (used, what) in [
                    (a.delay_seconds.is_some(), "`delay_seconds`"),
                    (a.freeze.is_some(), "`freeze`"),
                    (a.sequence.is_some(), "`sequence`"),
                    (a.render.is_some(), "`render`"),
                    (a.archive_to.is_some(), "`archive_to`"),
                    (a.public.is_some(), "`public`"),
                    (a.effects.iter().chain(a.on_done.iter()).any(|e| matches!(e, Effect::Delete(_))), "The `delete` effect"),
                ] {
                    if used {
                        gate(&at, what);
                    }
                }
            }
        }
        if let Some(b) = self.bindings {
            for (name, s) in &b.sources {
                if s.level.is_some() {
                    gate(&format!("bindings.sources.{name}.security"), "A source's `security`");
                }
            }
        }
    }

    /// In `0.2`, the standard interfaces' and capabilities' names are the language's.
    pub(super) fn standard_names(&self) {
        if !self.ont.is_0_2() {
            return;
        }
        let (interfaces, capabilities) = standard();
        for name in self.ont.interfaces.keys().chain(self.ont.object_types.keys()) {
            if interfaces.contains_key(name) {
                let section = if self.ont.interfaces.contains_key(name) { "interfaces" } else { "object_types" };
                self.error(
                    "reserved_name",
                    &format!("{section}.{name}"),
                    format!("`{name}` is one of the language's standard interfaces."),
                    format!("Implement it with `implements: [{name}]`, and give your own type or interface another name."),
                );
            }
        }
        for name in self.ont.capabilities.keys() {
            if capabilities.contains_key(name) {
                self.error(
                    "reserved_name",
                    &format!("capabilities.{name}"),
                    format!("`{name}` is one of the language's standard capabilities."),
                    format!("Ask for it with `needs_capability: {name}`, and give your own capability another name."),
                );
            }
        }
    }

    /// Declared capabilities, and the ones the file asks for.
    pub(super) fn capabilities_rules(&self) {
        for (name, c) in &self.ont.capabilities {
            let at = format!("capabilities.{name}");
            if !is_snake(name) {
                self.error("bad_name", &at, format!("`{name}` isn't in snake_case."), "Name capabilities like `blob_store`.");
            }
            for interface in &c.fills {
                if self.interface_named(interface).is_none() {
                    self.error(
                        "unknown_interface",
                        &format!("{at}.fills"),
                        format!("`{interface}` isn't an interface."),
                        name_fix(interface, self.ont.interfaces.keys().chain(standard().0.keys()).map(String::as_str)),
                    );
                }
            }
            for (op, o) in &c.operations {
                for (pname, p) in &o.params {
                    if !PRIMITIVES.contains(&p.ty.as_str()) {
                        self.error("unknown_type", &format!("{at}.operations.{op}.params.{pname}"), format!("`{}` isn't a parameter type.", p.ty), name_fix(&p.ty, PRIMITIVES));
                    }
                }
            }
        }
        let names = self.capability_names();
        for key in ["needs_capability", "optional_capability"] {
            let asked = if key == "needs_capability" { &self.ont.needs_capability } else { &self.ont.optional_capability };
            for name in asked {
                if self.capability_named(name).is_none() {
                    self.error(
                        "unknown_capability",
                        key,
                        format!("`{name}` isn't a capability."),
                        format!("{} Or declare it under `capabilities`, with its meaning and operations.", name_fix(name, names.iter().map(String::as_str))),
                    );
                }
            }
        }
        for name in &self.ont.needs_capability {
            if self.ont.optional_capability.contains(name) {
                self.error(
                    "capability_twice",
                    "optional_capability",
                    format!("`{name}` is both needed and optional."),
                    "Keep it in `needs_capability` if nothing works without it, or in `optional_capability` if it's only used when it's there.",
                );
            }
        }
    }

    /// A profile that says it meets a capability offers every operation of its contract, so a pack can use it.
    pub(super) fn profile_meets(&self, system: &str, p: &Profile) {
        let at = format!("connectors.{system}.meets");
        for name in &p.meets {
            let Some(c) = self.capability_named(name) else {
                self.error("unknown_capability", &at, format!("`{name}` isn't a capability."), name_fix(name, self.capability_names().iter().map(String::as_str)));
                continue;
            };
            for (op, want) in &c.operations {
                let oat = format!("connectors.{system}.operations.{op}");
                let Some(have) = p.operations.get(op) else {
                    self.error(
                        "capability_operation_missing",
                        &oat,
                        format!("`{system}` says it meets `{name}`, which needs the operation `{op}`, and it has none."),
                        format!("Add `{op}` with the parameters `{name}` gives it, or take `{name}` out of `meets`."),
                    );
                    continue;
                };
                for (pname, wp) in &want.params {
                    match have.params.get(pname) {
                        Some(hp) if hp.ty == wp.ty && (wp.required || !hp.required) => {}
                        Some(hp) => self.error(
                            "capability_param_mismatch",
                            &format!("{oat}.params.{pname}"),
                            format!(
                                "`{name}` gives `{op}` the parameter `{pname}` as {}{}, and `{system}` takes it as {}{}.",
                                wp.ty,
                                if wp.required { "" } else { ", optional" },
                                hp.ty,
                                if hp.required { "" } else { ", optional" },
                            ),
                            format!("Take `{pname}` as {}, and make it optional if `{name}` may leave it out.", wp.ty),
                        ),
                        None => self.error(
                            "capability_param_mismatch",
                            &format!("{oat}.params"),
                            format!("`{name}` gives `{op}` the parameter `{pname}`, and `{system}` doesn't take it."),
                            format!("Add `{pname}: {{ type: {} }}`.", wp.ty),
                        ),
                    }
                }
                for (pname, hp) in &have.params {
                    if hp.required && !want.params.contains_key(pname) {
                        self.error(
                            "capability_param_mismatch",
                            &format!("{oat}.params.{pname}"),
                            format!("`{system}`'s `{op}` needs `{pname}`, which a pack using `{name}` doesn't give."),
                            format!("Make `{pname}` optional with `required: false`, or take `{name}` out of `meets`."),
                        );
                    }
                }
                for (rname, rty) in &want.returns {
                    if have.returns.get(rname) != Some(rty) {
                        self.error(
                            "capability_return_missing",
                            &format!("{oat}.returns"),
                            format!("`{name}`'s `{op}` hands back `{rname}` as {rty}, and `{system}`'s doesn't."),
                            format!("Add `{rname}: {{ type: {rty} }}` under `returns`."),
                        );
                    }
                }
            }
        }
    }

    /// What a dotted path of one links reaches from a type, such as `client.email`, or why it reaches nothing.
    pub(super) fn reach(&self, ty: &str, path: &str) -> Result<Mem, String> {
        let mut owner = ty.to_string();
        let parts: Vec<&str> = path.split('.').collect();
        for (i, part) in parts.iter().enumerate() {
            let found = self.member(&owner, part);
            if i + 1 == parts.len() {
                return match found {
                    Mem::Missing => Err(format!("{owner} has no `{part}`")),
                    other => Ok(other),
                };
            }
            match found {
                Mem::One(next) => owner = next,
                Mem::Missing => return Err(format!("{owner} has no `{part}`")),
                _ => return Err(format!("`{part}` isn't a link to one record, so the path can't go on from it")),
            }
        }
        Err("the path is empty".to_string())
    }

    fn is_value(m: &Mem) -> bool {
        matches!(m, Mem::Property(_) | Mem::Function(_, false))
    }

    /// The clauses `0.2` adds to the actions of one type.
    pub(super) fn app_actions(&self, ty: &str, t: &ObjectType, path: &str) {
        let freezing: Vec<&String> = t.actions.iter().filter(|(_, a)| a.freeze.is_some()).map(|(n, _)| n).collect();
        if freezing.len() > 1 {
            self.error(
                "two_freezes",
                &format!("{path}.actions"),
                format!("{ty} is frozen by {} actions: {}.", freezing.len(), freezing.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")),
                "Freeze a record with one action, which finalizes it, and keep `freeze` on that one.",
            );
        }
        for (name, a) in &t.actions {
            let at = format!("{path}.actions.{name}");
            if let Some(delay) = a.delay_seconds {
                if !(SHORTEST_DELAY..=LONGEST_DELAY).contains(&delay) {
                    self.error(
                        "bad_delay",
                        &format!("{at}.delay_seconds"),
                        format!("`delay_seconds: {delay}` isn't allowed."),
                        format!("Give a whole number of seconds from {SHORTEST_DELAY} to {LONGEST_DELAY}, a day."),
                    );
                }
                if a.freeze.is_some() {
                    self.error(
                        "delay_with_freeze",
                        &format!("{at}.delay_seconds"),
                        "An action that freezes its record takes its number as it runs, so it can't wait.",
                        "Take out `delay_seconds`, or `freeze`.",
                    );
                }
            }
            if let Some(f) = &a.freeze {
                for part in &f.parts {
                    if !matches!(self.member(ty, part), Mem::Many(_)) {
                        self.error(
                            "bad_part",
                            &format!("{at}.freeze.parts"),
                            format!("`{part}` isn't one of {ty}'s links to many records."),
                            "A part is frozen with its record, so name a link to many, such as `lines`.",
                        );
                    }
                }
                for correction in &f.corrections {
                    if correction == name {
                        self.error(
                            "bad_correction",
                            &format!("{at}.freeze.corrections"),
                            format!("`{name}` freezes the record and is among its corrections, so it could freeze it twice."),
                            format!("Take `{name}` out of `corrections`."),
                        );
                    } else if !t.actions.contains_key(correction) {
                        self.error(
                            "unknown_action",
                            &format!("{at}.freeze.corrections"),
                            format!("`{correction}` isn't an action of {ty}."),
                            name_fix(correction, t.actions.keys().map(String::as_str)),
                        );
                    }
                }
            }
            if let Some(s) = &a.sequence {
                let sat = format!("{at}.sequence");
                if a.freeze.is_none() {
                    self.error("sequence_without_freeze", &sat, "A number from a sequence is given as the record is frozen, and this action doesn't freeze it.", "Add `freeze` to this action, or take out `sequence`.");
                }
                match t.properties.get(&s.property) {
                    Some(p) if p.ty == "string" => {}
                    Some(p) => self.error(
                        "bad_sequence_property",
                        &format!("{sat}.property"),
                        format!("The number goes in `{}`, which is {}, not a string.", s.property, p.ty),
                        "Give a string property, such as `number`.",
                    ),
                    None => self.error(
                        "bad_sequence_property",
                        &format!("{sat}.property"),
                        format!("The number goes in `{}`, which {ty} doesn't have.", s.property),
                        "Add it as a string property, or name one that's there.",
                    ),
                }
                if let Some(problem) = pattern_problem(&s.pattern) {
                    self.error("bad_sequence_pattern", &format!("{sat}.pattern"), format!("The sequence {problem}"), "Write it as `RE-{YYYY}-{0000}`.");
                }
            }
            if let Some(r) = &a.render {
                self.render(ty, t, a, r, &format!("{at}.render"));
            }
            if let Some(capability) = &a.archive_to {
                let cat = format!("{at}.archive_to");
                if a.render.is_none() {
                    self.error("archive_without_render", &cat, "`archive_to` files the document this action renders, and it renders none.", "Add `render`, or take out `archive_to`.");
                }
                if !self.ont.needs_capability.contains(capability) && !self.ont.optional_capability.contains(capability) {
                    self.error(
                        "capability_not_asked",
                        &cat,
                        format!("This files into `{capability}`, which the file doesn't ask for."),
                        format!("Add `{capability}` to `needs_capability`, or to `optional_capability` if the document is filed only when there's one."),
                    );
                } else if self.capability_named(capability).is_some_and(|c| !c.fills.iter().any(|i| i == "FileItem")) {
                    self.error(
                        "archive_not_files",
                        &cat,
                        format!("`{capability}` doesn't hold files, since its contract doesn't fill `FileItem`."),
                        "File documents into a capability that holds files, such as `blob_store`.",
                    );
                }
            }
            if let Some(p) = &a.public {
                self.public(ty, t, name, a, p, &format!("{at}.public"));
            }
            for (i, e) in a.effects.iter().enumerate().map(|(i, e)| (format!("effects[{i}]"), e)).chain(a.on_done.iter().enumerate().map(|(i, e)| (format!("on_done[{i}]"), e))) {
                if matches!(e, Effect::Delete(_)) {
                    let eat = format!("{at}.{i}");
                    if a.freeze.is_some() {
                        self.error("delete_on_freeze", &eat, "This action freezes its record and deletes one, and a frozen record is never deleted.", "Delete in an action of its own.");
                    }
                }
            }
        }
        // A correction runs on a frozen record, which is never deleted.
        for f in t.actions.values().filter_map(|a| a.freeze.as_ref()) {
            for correction in &f.corrections {
                let Some(c) = t.actions.get(correction) else { continue };
                if c.effects.iter().chain(c.on_done.iter()).any(|e| matches!(e, Effect::Delete(v) if v.trim() == "this")) {
                    self.error(
                        "delete_frozen",
                        &format!("{path}.actions.{correction}"),
                        format!("`{correction}` corrects a frozen {ty} and deletes it, and a frozen record is never deleted."),
                        format!("Take `{correction}` out of the corrections, or have it change the record instead, such as setting a state."),
                    );
                }
            }
        }
    }

    fn render(&self, ty: &str, t: &ObjectType, a: &Action, r: &Render, at: &str) {
        if a.freeze.is_none() {
            self.error("render_without_freeze", at, "A document is made from its record as it's frozen, and this action doesn't freeze it.", "Add `freeze` to this action, or take out `render`.");
        }
        let template_name = |name: &str, path: &str| {
            if !is_a_template_name(name) {
                self.error(
                    "bad_template_name",
                    path,
                    format!("`{name}` isn't a template's name."),
                    "Name a file in the pack's templates/ folder: lower-case letters, digits, dashes and underscores, ending .html, .xml, .csv or .txt, such as `invoice.html`.",
                );
            }
        };
        template_name(&r.template, &format!("{at}.template"));
        let parts = a.freeze.as_ref().map(|f| f.parts.clone()).unwrap_or_default();
        for path in &r.include {
            let ok = match self.reach(ty, path) {
                Ok(Mem::One(_) | Mem::Many(_)) => path.matches('.').count() <= 1,
                _ => false,
            };
            if !ok {
                self.error(
                    "bad_include",
                    &format!("{at}.include"),
                    format!("`{path}` isn't one of {ty}'s links, or one link of one."),
                    "Name a link, such as `client`, or a link of one, such as `corrects.lines`.",
                );
            } else if let Some((first, _)) = path.split_once('.')
                && !r.include.iter().any(|i| i == first)
                && !parts.iter().any(|p| p == first)
            {
                self.error("bad_include", &format!("{at}.include"), format!("The document reads `{path}` but not `{first}`."), format!("Add `{first}` to `include` too."));
            }
        }
        if let Some(e) = &r.einvoice {
            if !EINVOICE_PROFILES.contains(&e.profile.as_str()) {
                self.error(
                    "unknown_einvoice",
                    &format!("{at}.einvoice.profile"),
                    format!("`{}` isn't an e-invoice the language knows.", e.profile),
                    format!("Use `profile: {}`.", EINVOICE_PROFILES.join(", ")),
                );
            }
            template_name(&e.template, &format!("{at}.einvoice.template"));
        }
        if let Some(file_name) = &r.file_name
            && (file_name.trim().is_empty() || file_name.chars().count() > 120 || file_name.chars().any(|c| c.is_control() || c == '/' || c == '\\'))
        {
            self.error(
                "bad_file_name",
                &format!("{at}.file_name"),
                format!("`{file_name}` can't name a file."),
                "Give a short name without a slash, such as `invoice.pdf`, or leave it out.",
            );
        }
        let _ = t;
    }

    fn public(&self, ty: &str, t: &ObjectType, action: &str, a: &Action, p: &Public, at: &str) {
        if !PUBLIC_KINDS.contains(&p.kind.as_str()) {
            self.error(
                "bad_public_kind",
                &format!("{at}.kind"),
                format!("`kind: {}` isn't a kind of public page.", p.kind),
                "Use `kind: sign` for a link to sign a frozen record, or `kind: request` for a form that makes one.",
            );
            return;
        }
        if !is_snake(&p.name) {
            self.error("bad_name", &format!("{at}.name"), format!("`{}` isn't a plain name.", p.name), "Name it in snake_case, such as `signing`.");
        }
        if p.label.trim().is_empty() {
            self.error("missing_key", &format!("{at}.label"), "A public page needs a `label`.", "Give the words people see on its button or link.");
        }
        let has = |key: bool, what: &str| {
            if key {
                let kind = if p.kind == "sign" { "for signing, which asks nothing" } else { "a request form" };
                self.error("wrong_public_key", &format!("{at}.{what}"), format!("This page is {kind}, so it has no `{what}`."), format!("Take out `{what}`."));
            }
        };
        if p.kind == "sign" {
            has(!p.fields.is_empty(), "fields");
            has(!p.set.is_empty(), "set");
            if !t.actions.values().any(|x| x.freeze.is_some()) {
                self.error(
                    "sign_not_frozen",
                    at,
                    format!("A {ty} is signed as it was frozen, and no action of {ty} freezes it."),
                    format!("Give the action that finalizes a {ty} `freeze`, or make this a request form."),
                );
            }
            if a.target == "none" || a.params.values().any(|x| x.required) {
                self.error(
                    "sign_takes_nothing",
                    at,
                    format!("Signing runs `{action}` on the record, and a person outside gives it nothing."),
                    "Sign with an action that works on its record and needs no parameters.",
                );
            }
            match &p.signer_email {
                None => self.error(
                    "sign_without_signer",
                    &format!("{at}.signer"),
                    "A signing page needs to know where to send its link.",
                    "Add `signer: { name: client.name, email: client.email }`, naming where on the record the signer's address is.",
                ),
                Some(_) => {
                    for (what, path) in [("name", &p.signer_name), ("email", &p.signer_email)] {
                        let Some(path) = path else { continue };
                        if !self.reach(ty, path).is_ok_and(|m| Self::is_value(&m)) {
                            self.error(
                                "bad_signer",
                                &format!("{at}.signer.{what}"),
                                format!("The signer's {what} is `{path}`, which isn't a value of {ty} or one of its links."),
                                "Name one, such as `client.email`.",
                            );
                        }
                    }
                }
            }
            if p.shows.is_empty() {
                self.error("bad_shows", &format!("{at}.shows"), "The signing page shows nothing.", "Give `shows`: the record's values the page shows, such as `[name, number]`.");
            }
            for path in &p.shows {
                if path.contains('.') || !Self::is_value(&self.member(ty, path)) {
                    self.error(
                        "bad_shows",
                        &format!("{at}.shows"),
                        format!("`{path}` isn't one of {ty}'s own values."),
                        "Name its properties or record functions, such as `name`.",
                    );
                }
            }
            match &p.template {
                None => self.error("missing_key", &format!("{at}.template"), "A signing page needs a `template` for its protocol page.", "Name an HTML template in templates/, such as `signature.html`."),
                Some(name) if !is_a_template_name(name) => self.error(
                    "bad_template_name",
                    &format!("{at}.template"),
                    format!("`{name}` isn't a template's name."),
                    "Name an HTML template in templates/, such as `signature.html`.",
                ),
                Some(_) => {}
            }
            return;
        }
        has(!p.shows.is_empty(), "shows");
        has(p.template.is_some(), "template");
        has(p.signer_email.is_some() || p.signer_name.is_some(), "signer");
        if a.target != "none" {
            self.error(
                "request_needs_create",
                at,
                format!("A request form makes a record, and `{action}` works on one."),
                "Use an action with `target: none` that creates the record.",
            );
        }
        if p.fields.is_empty() || p.fields.len() > MOST_FIELDS {
            self.error(
                "bad_fields",
                &format!("{at}.fields"),
                format!("The form asks for {} things.", p.fields.len()),
                format!("Give between 1 and {MOST_FIELDS} fields, each `- {{ param: name, label: \"Your name\" }}`."),
            );
        }
        for field in &p.fields {
            match a.params.get(&field.param) {
                // A person outside can read no records, so a form only asks for values.
                Some(x) if self.type_exists(&x.ty) => self.error(
                    "field_is_record",
                    &format!("{at}.fields"),
                    format!("`{}` is a record, and a person outside can't pick one.", field.param),
                    "Set it with `set`, or leave it out.",
                ),
                Some(_) => {}
                None => self.error(
                    "unknown_param",
                    &format!("{at}.fields"),
                    format!("`{action}` has no parameter `{}`.", field.param),
                    name_fix(&field.param, a.params.keys().map(String::as_str)),
                ),
            }
        }
        for (name, value) in &p.set {
            let Some(x) = a.params.get(name) else {
                self.error("unknown_param", &format!("{at}.set.{name}"), format!("`{action}` has no parameter `{name}`."), name_fix(name, a.params.keys().map(String::as_str)));
                continue;
            };
            let fits = match (x.ty.as_str(), value) {
                ("enum", serde_json::Value::String(s)) => x.values.contains(s),
                ("string" | "text", serde_json::Value::String(_)) => true,
                ("integer", serde_json::Value::Number(n)) => n.is_i64(),
                ("decimal", serde_json::Value::Number(_)) => true,
                ("boolean", serde_json::Value::Bool(_)) => true,
                _ => false,
            };
            if !fits {
                self.error(
                    "wrong_value_type",
                    &format!("{at}.set.{name}"),
                    format!("`{name}` is {}, and the form sets it to `{value}`.", x.ty),
                    if x.ty == "enum" { format!("Use one of: {}.", x.values.join(", ")) } else { format!("Give a plain {} value.", x.ty) },
                );
            }
        }
        for (name, x) in &a.params {
            if x.required && !p.fields.iter().any(|f| &f.param == name) && !p.set.contains_key(name) {
                self.error(
                    "missing_parameter",
                    at,
                    format!("The form neither asks for nor sets `{name}`, which `{action}` needs."),
                    "Add it to `fields` or `set`.",
                );
            }
        }
    }

    /// Public pages are found by name, so each has its own across the file.
    pub(super) fn public_names(&self) {
        let mut seen: HashMap<&str, String> = HashMap::new();
        for (ty, t) in &self.ont.object_types {
            for (name, a) in &t.actions {
                let Some(p) = &a.public else { continue };
                let here = format!("{ty}.{name}");
                if let Some(other) = seen.insert(p.name.as_str(), here.clone()) {
                    self.error(
                        "duplicate_public",
                        &format!("object_types.{ty}.actions.{name}.public.name"),
                        format!("`{}` names public pages on both {other} and {here}.", p.name),
                        "Give each public page its own name.",
                    );
                }
            }
        }
    }

    /// `delete` removes one record. It's kept in history, and the engine refuses it on a frozen record.
    pub(super) fn delete_effect(&self, value: &str, scope: Scope<'_>, at: &str) {
        let Some((got, _, _, _)) = self.expression(value, scope, &format!("{at}.delete")) else { return };
        match got {
            Ty::Rec(target) if target == "Document" => self.error(
                "bad_delete",
                &format!("{at}.delete"),
                "A document isn't deleted by an action.",
                "Delete the record it's linked to, or unlink it.",
            ),
            Ty::Rec(target) => {
                let bound = self.bindings.is_some_and(|b| b.bindings.iter().any(|x| x.object_type == target && x.authority == "source"));
                if bound {
                    self.warn(
                        "delete_source_owned",
                        &format!("{at}.delete"),
                        format!("A source fills {target}, so the next sync brings back a record deleted here."),
                        "Call the source to delete it there, or mark it with a property instead.",
                    );
                }
            }
            Ty::Any | Ty::Null => {}
            Ty::List(_) => self.error(
                "bad_delete",
                &format!("{at}.delete"),
                "`delete` takes one record, and this gives a list.",
                "Name one record, such as `this` or `params.line`.",
            ),
            other => self.error(
                "bad_delete",
                &format!("{at}.delete"),
                format!("`delete` takes a record, and this gives {}.", other.describe()),
                "Name one record, such as `this` or `params.line`.",
            ),
        }
    }

    /// In `0.2`, an implementing enum has every value its interface's has, and an implementing link goes as its
    /// interface's does, to the same type or one that implements the interface it names.
    pub(super) fn implements_0_2(&self, t: &ObjectType, imp: &Implements, interface: &Interface, at: &str) {
        let mapped = |name: &str| imp.map.get(name).map(String::as_str).unwrap_or(name).to_string();
        for (name, p) in &interface.properties {
            let own = mapped(name);
            if p.ty == "enum"
                && let Some(q) = t.properties.get(&own).filter(|q| q.ty == "enum")
            {
                let missing: Vec<&String> = p.values.iter().filter(|v| !q.values.contains(v)).collect();
                if !missing.is_empty() {
                    self.error(
                        "interface_enum_values",
                        at,
                        format!("`{}` needs `{own}` to have {}.", imp.interface, missing.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(", ")),
                        format!("Add them to `{own}`'s values. Something that relies on `{}` sets them.", imp.interface),
                    );
                }
            }
        }
        for (name, l) in &interface.links {
            let own = mapped(name);
            let Some(have) = t.links.get(&own) else { continue };
            if have.cardinality != l.cardinality {
                self.error(
                    "interface_link_mismatch",
                    at,
                    format!("`{}`'s `{name}` is a link to {}, and `{own}` is a link to {}.", imp.interface, l.cardinality, have.cardinality),
                    format!("Make `{own}` `cardinality: {}`.", l.cardinality),
                );
            }
            let to_interface = self.interface_named(&l.to).is_some();
            let fits = if to_interface {
                self.ont.object_types.get(&have.to).is_some_and(|target| target.implements.iter().any(|i| i.interface == l.to))
            } else {
                have.to == l.to
            };
            if !fits {
                self.error(
                    "interface_link_mismatch",
                    at,
                    format!("`{}`'s `{name}` goes to {}, and `{own}` goes to {}.", imp.interface, l.to, have.to),
                    if to_interface { format!("Have {} implement `{}`, or link to a type that does.", have.to, l.to) } else { format!("Link `{own}` to {}.", l.to) },
                );
            }
        }
    }

    /// A binding fills nothing less protected than the floor of the sources it reads.
    pub(super) fn source_floors(&self, b: &Bindings, binding: &Binding, at: &str) {
        let mut floor: Option<(usize, &str, &str)> = None;
        for source in binding.read_sources() {
            let Some((name, s)) = b.sources.get_key_value(&source) else { continue };
            let Some(level) = &s.level else { continue };
            let index = self.level_index(level);
            if floor.is_none_or(|(f, _, _)| index > f) {
                floor = Some((index, name.as_str(), level.as_str()));
            }
        }
        let Some((floor, source, level)) = floor else { return };
        let ty = &binding.object_type;
        let members = binding.columns.keys().map(|n| (n, "columns")).chain(binding.links.keys().map(|n| (n, "links")));
        for (name, section) in members {
            if matches!(self.member(ty, name), Mem::Missing) {
                continue;
            }
            let need = self.member_need(ty, name);
            if need.level < floor {
                let below = self.ont.levels.get(need.level).cloned().unwrap_or_default();
                self.error(
                    "below_source_floor",
                    &format!("{at}.{section}.{name}"),
                    format!("`{name}` is filled from `{source}`, which is kept at `{level}` or above, and reading {ty}'s `{name}` needs only `{below}`."),
                    format!("Raise {ty}'s `read`, or `{name}`'s own requirement, to `{level}`, or lower `{source}`'s floor if what it holds really is less sensitive."),
                );
            }
        }
    }

    /// Each source's floor names a level.
    pub(super) fn source_levels(&self, b: &Bindings) {
        for (name, s) in &b.sources {
            if let Some(level) = &s.level
                && !self.ont.levels.contains(level)
            {
                self.error(
                    "unknown_level",
                    &format!("bindings.sources.{name}.security.level"),
                    format!("`{level}` isn't a security level."),
                    name_fix(level, self.ont.levels.iter().map(String::as_str)),
                );
            }
        }
    }
}
