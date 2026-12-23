//! What language 0.2 adds (spec sections 2, 8, 10, 13 and 14): what an app means, on its actions, a type's icon, the
//! standard interfaces, the capabilities a file needs, and a source's level floor. Each case changes a valid 0.2 model in one
//! place and names the error it must produce, and each error says how to fix it. A 0.1 file compiles as it did.

use sepia_ontology::{Inputs, Outcome, compile, compile_full};

const BASE: &str = r#"
language: "0.2"
levels: [public, internal, confidential]
needs_capability: [mailbox]
optional_capability: [blob_store]
object_types:
  Client:
    meaning: "A firm we work for."
    title: name
    icon: building
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      email: { type: string, meaning: "Where its invoices go." }
      source: { type: enum, values: [website, referral], meaning: "How it found us." }
      size: { type: integer, meaning: "How many people work there." }
    actions:
      register:
        meaning: "Add a client."
        use_when: "Someone new asks for work."
        context: []
        target: none
        params:
          name: { type: string, meaning: "Its name." }
          email: { type: string, required: false, meaning: "Its address." }
          source: { type: enum, values: [website, referral], meaning: "How it found us." }
          size: { type: integer, required: false, meaning: "How many work there." }
          referrer: { type: Client, required: false, meaning: "Who sent it." }
        effects:
          - create: Client
            set: { name: params.name, email: params.email, source: params.source, size: params.size }
        undo: irreversible
        public:
          kind: request
          name: work_request
          label: "Ask for work"
          fields:
            - { param: name, label: "Your firm" }
            - { param: email }
          set: { source: website }
    security:
      read: { level: internal }
      actions:
        register: { run: { level: internal }, eyes: 0 }

  Invoice:
    meaning: "A bill we send a client."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What it's for." }
      number: { type: string, meaning: "Its number, given as it's finalized." }
      state: { type: enum, values: [draft, issued, paid], meaning: "Where it stands." }
      total: { type: decimal, meaning: "What it bills." }
    links:
      client: { to: Client, cardinality: one, inverse: invoices, meaning: "Who it bills." }
      corrects: { to: Invoice, cardinality: one, inverse: corrected_by, meaning: "The invoice this one corrects." }
    actions:
      finalize:
        meaning: "Finalize the invoice: it takes the next number and is frozen with its lines."
        use_when: "It's ready to go to the client."
        context: [name, total]
        allowed_if: "state == 'draft'"
        effects:
          - set: { state: issued }
        undo: irreversible
        freeze:
          parts: [lines]
          corrections: [mark_paid, sign]
        sequence: { property: number, pattern: "RE-{YYYY}-{0000}" }
        render:
          template: invoice.html
          include: [client, corrects, corrects.lines]
          einvoice: { profile: facturx-en16931, template: factur-x.xml }
        archive_to: blob_store
      mark_paid:
        meaning: "Mark it paid."
        use_when: "The money came in."
        context: [total]
        effects:
          - set: { state: paid }
        undo: irreversible
        delay_seconds: 300
      sign:
        meaning: "The client signs it."
        use_when: "The client agrees to it."
        context: [name]
        effects:
          - set: { state: paid }
        undo: irreversible
        public:
          kind: sign
          name: signing
          label: "Send for signing"
          signer: { name: client.name, email: client.email }
          shows: [name, number, total]
          template: signature.html
      drop_line:
        meaning: "Take a line off the draft."
        use_when: "It lists something it shouldn't."
        context: [state]
        params:
          line: { type: Line, meaning: "The line to take off." }
        allowed_if: "state == 'draft'"
        effects:
          - delete: params.line
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        finalize: { run: { level: internal }, eyes: 0 }
        mark_paid: { run: { level: internal }, eyes: 0 }
        sign: { run: { level: internal }, eyes: 0 }
        drop_line: { run: { level: internal }, eyes: 0 }

  Line:
    meaning: "One line of an invoice."
    title: label
    properties:
      label: { type: string, required: true, meaning: "What it's for." }
    links:
      invoice: { to: Invoice, cardinality: one, inverse: lines, meaning: "The invoice it's on." }
    security:
      read: { level: internal }

  Thread:
    meaning: "A conversation with someone outside."
    title: subject
    implements: [Threadable]
    properties:
      subject: { type: string, meaning: "What it's about." }
      correspondent: { type: string, meaning: "Who last wrote." }
      state: { type: enum, values: [waiting_on_us, waiting_on_them, closed], meaning: "Who it waits on." }
      first_message_at: { type: timestamp, meaning: "Its first message." }
      last_message_at: { type: timestamp, meaning: "Its latest message." }
      message_count: { type: integer, meaning: "How many messages." }
      last_message_id: { type: string, meaning: "The latest message's id." }
    security:
      read: { level: internal }

  Folder:
    meaning: "A folder in the file store."
    title: path
    implements: [FileContainer]
    properties:
      path: { type: string, meaning: "Where it is." }
      name: { type: string, meaning: "Its name." }
    links:
      parent: { to: Folder, cardinality: one, inverse: folders, meaning: "The folder it's in." }
    security:
      read: { level: internal }

  File:
    meaning: "A file in the file store."
    title: name
    implements:
      - { interface: FileItem, map: { kind: media_type } }
    properties:
      path: { type: string, meaning: "Where it is." }
      name: { type: string, meaning: "Its name." }
      size: { type: integer, meaning: "How big it is." }
      media_type: { type: string, meaning: "What sort of file." }
      modified: { type: timestamp, meaning: "When it changed." }
    links:
      folder: { to: Folder, cardinality: one, inverse: files, meaning: "The folder it's in." }
    security:
      read: { level: internal }
"#;

const MAILBOX: &str = r#"
connector: mail
type: mail
meets: [mailbox]
security: { level: confidential }
operations:
  compose:
    params:
      to: { type: string }
      subject: { type: string }
      text: { type: text }
      attach_finalized: { type: boolean, required: false }
    returns:
      message_id: { type: string }
  reply:
    params:
      to: { type: string }
      subject: { type: string }
      text: { type: text }
      in_reply_to: { type: string, required: false }
    returns:
      message_id: { type: string }
"#;

const BINDINGS: &str = r#"
language: "0.2"
sources:
  files: { connector: lake, security: { level: internal } }
bindings:
  - object_type: Folder
    from: files.lake.folders
    source_key: path
    columns: { path: path, name: name }
  - object_type: File
    from: files.lake.files
    source_key: path
    columns: { path: path, name: name, size: size }
    links:
      folder: { column: folder }
"#;

fn inputs(ontology: &str) -> Inputs {
    Inputs { ontology: ontology.to_string(), bindings: None, connectors: vec![("mailbox".into(), MAILBOX.into())] }
}

fn codes(outcome: &Outcome) -> Vec<String> {
    outcome.errors.iter().map(|d| d.code.clone()).collect()
}

#[track_caller]
fn changed(from: &str, to: &str) -> String {
    assert!(BASE.contains(from), "the base model doesn't contain: {from}");
    BASE.replacen(from, to, 1)
}

/// Checks a model is refused with this error, and that every error names its place and a fix.
#[track_caller]
fn refused(outcome: Outcome, code: &str) {
    assert!(codes(&outcome).contains(&code.to_string()), "expected `{code}`, got {:#?}", outcome.errors);
    for d in &outcome.errors {
        assert!(!d.fix.is_empty(), "{} has no fix", d.code);
        assert!(!d.path.is_empty(), "{} has no path", d.code);
    }
    assert!(!outcome.ok);
    assert!(outcome.model.is_none());
}

#[track_caller]
fn fails(from: &str, to: &str, code: &str) {
    refused(compile(&inputs(&changed(from, to))), code);
}

#[track_caller]
fn model_of(ontology: &str) -> serde_json::Value {
    compile_full(&inputs(ontology)).unwrap_or_else(|o| panic!("{:#?}", o.errors)).model
}

#[test]
fn the_base_compiles_clean() {
    let outcome = compile(&inputs(BASE));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(outcome.warnings.is_empty(), "{:#?}", outcome.warnings);
    let with = compile(&Inputs { bindings: Some(BINDINGS.into()), ..inputs(BASE) });
    assert!(with.ok, "{:#?}", with.errors);
}

#[test]
fn the_model_says_what_the_app_means() {
    let model = model_of(BASE);
    let finalize = &model["object_types"]["Invoice"]["actions"]["finalize"];
    assert_eq!(finalize["freeze"]["parts"], serde_json::json!(["lines"]));
    assert_eq!(finalize["sequence"]["pattern"], "RE-{YYYY}-{0000}");
    assert_eq!(finalize["render"]["einvoice"]["profile"], "facturx-en16931");
    assert_eq!(finalize["archive_to"], "blob_store");
    assert_eq!(model["object_types"]["Invoice"]["actions"]["mark_paid"]["delay_seconds"], 300);
    assert_eq!(model["object_types"]["Invoice"]["actions"]["sign"]["public"]["kind"], "sign");
    assert_eq!(model["object_types"]["Invoice"]["actions"]["drop_line"]["deletes"], serde_json::json!(["params.line"]));
    assert_eq!(model["object_types"]["Client"]["actions"]["register"]["public"]["set"]["source"], "website");
    assert_eq!(model["needs_capability"], serde_json::json!(["mailbox"]));
    assert_eq!(model["object_types"]["Thread"]["implements"], serde_json::json!(["Threadable"]));
    // An action that says none of it reads as a 0.1 action does.
    let plain = &model["object_types"]["Line"];
    assert!(plain["actions"].as_object().unwrap().is_empty());
    let compiled = compile_full(&inputs(BASE)).unwrap();
    let invoice = &compiled.ontology.object_types["Invoice"];
    assert_eq!(invoice.actions["finalize"].freeze.as_ref().unwrap().corrections, vec!["mark_paid", "sign"]);
    assert!(invoice.actions["finalize"].uses_0_2() && !compiled.ontology.object_types["Client"].actions["register"].effects.is_empty());
}

// A type names its icon as one word. The language keeps no list of icons: whatever draws them decides which it has.

#[test]
fn a_type_names_its_icon_in_a_word() {
    let model = compile(&inputs(BASE)).model.unwrap();
    assert_eq!(model["object_types"]["Client"]["icon"], "building");
    // A type that names none has none, and is drawn from its shape.
    assert_eq!(model["object_types"]["Line"]["icon"], serde_json::Value::Null);
    let named = |icon: &str| compile(&inputs(&BASE.replacen("    icon: building\n", &format!("    icon: {icon}\n"), 1)));
    assert!(named("file_invoice").ok && named("box_3").ok);
    for wrong in ["Ship", "file-invoice", "\"two words\"", "\"\""] {
        let outcome = named(wrong);
        let d = outcome.errors.iter().find(|d| d.code == "bad_icon").unwrap_or_else(|| panic!("{wrong} should be refused: {:#?}", outcome.errors));
        assert_eq!(d.path, "object_types.Client.icon");
        assert!(d.fix.contains("underscores"), "{}", d.fix);
    }
}

// A 0.1 file compiles as it always did, and can't use what 0.2 adds.

#[test]
fn a_0_1_file_cant_use_what_0_2_adds() {
    let old = BASE.replacen("language: \"0.2\"", "language: \"0.1\"", 1);
    let outcome = compile(&inputs(&old));
    let errors: Vec<&str> = outcome.errors.iter().map(|d| d.code.as_str()).collect();
    assert!(errors.iter().all(|c| *c == "needs_0_2" || *c == "unknown_interface"), "{:#?}", outcome.errors);
    for (path, what) in [
        ("needs_capability", "`needs_capability`"),
        ("object_types.Client.icon", "A type's `icon`"),
        ("object_types.Invoice.actions.finalize", "`freeze`"),
        ("object_types.Invoice.actions.finalize", "`sequence`"),
        ("object_types.Invoice.actions.finalize", "`render`"),
        ("object_types.Invoice.actions.finalize", "`archive_to`"),
        ("object_types.Invoice.actions.mark_paid", "`delay_seconds`"),
        ("object_types.Invoice.actions.sign", "`public`"),
        ("object_types.Invoice.actions.drop_line", "The `delete` effect"),
    ] {
        let found = outcome.errors.iter().find(|d| d.code == "needs_0_2" && d.path == path && d.message.starts_with(what));
        let found = found.unwrap_or_else(|| panic!("no needs_0_2 for {what} at {path}: {:#?}", outcome.errors));
        assert!(found.fix.contains("language: \"0.2\""), "{}", found.fix);
    }
    // A standard interface is 0.2's, so a 0.1 file is told where it comes from.
    let interface = outcome.errors.iter().find(|d| d.code == "unknown_interface").expect("Threadable is unknown in 0.1");
    assert!(interface.fix.contains("0.2"), "{}", interface.fix);
    // A source's floor is 0.2's too.
    let floor = compile(&Inputs { bindings: Some(BINDINGS.into()), ..inputs(&old) });
    assert!(floor.errors.iter().any(|d| d.code == "needs_0_2" && d.path == "bindings.sources.files.security"), "{:#?}", floor.errors);
}

#[test]
fn a_0_1_file_may_declare_its_own_interface_with_a_standard_name() {
    let text = r#"
language: "0.1"
levels: [internal, confidential]
interfaces:
  Threadable:
    meaning: "Our own idea of a thread."
    properties:
      subject: { type: string, meaning: "Its subject." }
object_types:
  Note:
    meaning: "A note."
    title: subject
    implements: [Threadable]
    properties:
      subject: { type: string, meaning: "Its subject." }
    security:
      read: { level: internal }
"#;
    let outcome = compile(&inputs(text));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    // In 0.2 the name is the language's.
    refused(compile(&inputs(&text.replacen("\"0.1\"", "\"0.2\"", 1))), "reserved_name");
}

#[test]
fn an_unknown_language_says_which_ones_there_are() {
    let outcome = compile(&inputs(&changed("language: \"0.2\"", "language: \"0.3\"")));
    let d = outcome.errors.iter().find(|d| d.code == "unsupported_language").expect("unsupported_language");
    assert!(d.fix.contains("0.2") && d.fix.contains("0.1"), "{}", d.fix);
}

// delay_seconds

#[test]
fn a_delay_is_from_ten_seconds_to_a_day() {
    fails("delay_seconds: 300", "delay_seconds: 5", "bad_delay");
    fails("delay_seconds: 300", "delay_seconds: 90000", "bad_delay");
    fails("delay_seconds: 300", "delay_seconds: soon", "wrong_shape");
}

#[test]
fn an_action_that_freezes_cant_wait() {
    fails("        archive_to: blob_store\n", "        archive_to: blob_store\n        delay_seconds: 60\n", "delay_with_freeze");
}

// freeze, sequence, render and archive_to

#[test]
fn freezing_names_parts_and_corrections_of_its_type() {
    fails("parts: [lines]", "parts: [client]", "bad_part");
    fails("corrections: [mark_paid, sign]", "corrections: [mark_payd, sign]", "unknown_action");
    fails("corrections: [mark_paid, sign]", "corrections: [finalize, sign]", "bad_correction");
    fails("          - set: { state: paid }\n        undo: irreversible\n        delay_seconds: 300\n", "          - set: { state: paid }\n        undo: irreversible\n        freeze: true\n", "two_freezes");
    fails("        freeze:\n          parts: [lines]\n          corrections: [mark_paid, sign]\n", "        freeze: [lines]\n", "wrong_shape");
}

#[test]
fn a_sequence_numbers_a_frozen_record_in_a_string() {
    fails("sequence: { property: number, pattern: \"RE-{YYYY}-{0000}\" }", "sequence: { property: total, pattern: \"RE-{YYYY}-{0000}\" }", "bad_sequence_property");
    fails("sequence: { property: number, pattern: \"RE-{YYYY}-{0000}\" }", "sequence: { property: numbr, pattern: \"RE-{YYYY}-{0000}\" }", "bad_sequence_property");
    for pattern in ["RE-{YYYY}", "RE-{0000}-{00}", "RE-{DD}-{0000}", "RE/{YYYY}/{0000}", "RE-{YYYY-{0000}"] {
        fails("pattern: \"RE-{YYYY}-{0000}\"", &format!("pattern: \"{pattern}\""), "bad_sequence_pattern");
    }
    let unfrozen = changed("        freeze:\n          parts: [lines]\n          corrections: [mark_paid, sign]\n", "");
    let outcome = compile(&inputs(&unfrozen));
    for code in ["sequence_without_freeze", "render_without_freeze", "sign_not_frozen"] {
        assert!(codes(&outcome).contains(&code.to_string()), "expected `{code}`, got {:?}", codes(&outcome));
    }
}

#[test]
fn a_document_is_rendered_from_a_template_and_reads_only_links() {
    fails("template: invoice.html", "template: Invoice.HTML", "bad_template_name");
    fails("template: invoice.html", "template: ../invoice.html", "bad_template_name");
    fails("include: [client, corrects, corrects.lines]", "include: [client, total]", "bad_include");
    fails("include: [client, corrects, corrects.lines]", "include: [client, corrects.lines]", "bad_include");
    fails("include: [client, corrects, corrects.lines]", "include: [client, corrects, corrects.client.invoices]", "bad_include");
    fails("einvoice: { profile: facturx-en16931, template: factur-x.xml }", "einvoice: { profile: xrechnung, template: factur-x.xml }", "unknown_einvoice");
    fails("einvoice: { profile: facturx-en16931, template: factur-x.xml }", "einvoice: { profile: facturx-en16931, template: factur-x.xml }\n          file_name: \"a/b.pdf\"", "bad_file_name");
}

#[test]
fn a_document_is_archived_only_in_a_file_store_the_file_asks_for() {
    fails("optional_capability: [blob_store]\n", "", "capability_not_asked");
    fails("        archive_to: blob_store\n", "        archive_to: mailbox\n", "archive_not_files");
    let unrendered = changed("        render:\n          template: invoice.html\n          include: [client, corrects, corrects.lines]\n          einvoice: { profile: facturx-en16931, template: factur-x.xml }\n", "");
    refused(compile(&inputs(&unrendered)), "archive_without_render");
}

// delete

#[test]
fn delete_takes_one_record_and_never_a_frozen_one() {
    fails("- delete: params.line", "- delete: name", "bad_delete");
    fails("- delete: params.line", "- delete: lines", "bad_delete");
    fails("- delete: params.line", "- delete: lne", "unknown_member");
    // An action that freezes a record doesn't delete one.
    fails("          - set: { state: issued }\n", "          - set: { state: issued }\n          - delete: this\n", "delete_on_freeze");
    // A correction runs on a frozen record, which is never deleted.
    fails("          - set: { state: paid }\n        undo: irreversible\n        delay_seconds: 300\n", "          - delete: this\n        undo: irreversible\n        delay_seconds: 300\n", "delete_frozen");
}

#[test]
fn deleting_what_a_source_fills_is_a_warning() {
    let text = changed(
        "    security:\n      read: { level: internal }\n\n  File:",
        "    actions:\n      forget:\n        meaning: \"Forget the folder.\"\n        use_when: \"It's gone.\"\n        context: [path]\n        effects:\n          - delete: this\n        undo: irreversible\n    security:\n      read: { level: internal }\n      actions:\n        forget: { run: { level: internal }, eyes: 0 }\n\n  File:",
    );
    let outcome = compile(&Inputs { bindings: Some(BINDINGS.into()), ..inputs(&text) });
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert!(outcome.warnings.iter().any(|d| d.code == "delete_source_owned" && !d.fix.is_empty()), "{:#?}", outcome.warnings);
}

// public

#[test]
fn a_signing_page_signs_a_frozen_record_and_asks_nothing() {
    fails("          kind: sign\n", "          kind: draw\n", "bad_public_kind");
    fails("          name: signing\n", "          name: Signing\n", "bad_name");
    fails("          name: signing\n", "          name: work_request\n", "duplicate_public");
    fails("          signer: { name: client.name, email: client.email }\n", "", "sign_without_signer");
    fails("signer: { name: client.name, email: client.email }", "signer: { name: client.name, email: client.mail }", "bad_signer");
    fails("signer: { name: client.name, email: client.email }", "signer: { name: client, email: client.email }", "bad_signer");
    fails("shows: [name, number, total]", "shows: [name, client.name]", "bad_shows");
    fails("shows: [name, number, total]", "shows: []", "bad_shows");
    fails("          template: signature.html\n", "", "missing_key");
    fails("          template: signature.html\n", "          template: signature.html\n          fields: [{ param: name }]\n", "wrong_public_key");
    // Signing needs nothing from the person outside.
    fails(
        "        context: [name]\n        effects:\n          - set: { state: paid }\n",
        "        context: [name]\n        params:\n          note: { type: string, meaning: \"A note.\" }\n        effects:\n          - set: { state: paid }\n",
        "sign_takes_nothing",
    );
}

#[test]
fn a_request_form_makes_a_record_from_plain_values() {
    fails("            - { param: email }\n", "            - { param: email }\n            - { param: referrer }\n", "field_is_record");
    fails("            - { param: email }\n", "            - { param: mail }\n", "unknown_param");
    fails("          set: { source: website }\n", "          set: { source: radio }\n", "wrong_value_type");
    fails("          set: { source: website }\n", "          set: { source: website, size: many }\n", "wrong_value_type");
    fails("          set: { source: website }\n", "          set: { origin: website }\n", "unknown_param");
    fails("          set: { source: website }\n", "", "missing_parameter");
    fails("          set: { source: website }\n", "          set: { source: website }\n          shows: [name]\n", "wrong_public_key");
    let many: String = (0..13).map(|_| "            - { param: email }\n").collect();
    fails("            - { param: name, label: \"Your firm\" }\n            - { param: email }\n", &format!("            - {{ param: name }}\n{many}"), "bad_fields");
    // A form on an action that works on a record would run it on nothing.
    fails("          kind: sign\n", "          kind: request\n          fields: [{ param: name }]\n", "request_needs_create");
}

// Standard interfaces

#[test]
fn a_thread_has_what_a_mailbox_fills() {
    fails("values: [waiting_on_us, waiting_on_them, closed]", "values: [waiting_on_us, closed]", "interface_enum_values");
    fails("      last_message_id: { type: string, meaning: \"The latest message's id.\" }\n", "", "interface_member_missing");
    fails("      message_count: { type: integer, meaning: \"How many messages.\" }", "      message_count: { type: string, meaning: \"How many messages.\" }", "interface_type_mismatch");
}

#[test]
fn a_file_is_in_a_folder_that_is_a_file_container() {
    fails("    implements: [FileContainer]\n", "", "interface_link_mismatch");
    fails("      folder: { to: Folder, cardinality: one, inverse: files", "      folder: { to: Folder, cardinality: many, inverse: files", "interface_link_mismatch");
    fails("{ interface: FileItem, map: { kind: media_type } }", "{ interface: FileItem }", "interface_member_missing");
    fails("    implements: [Threadable]\n", "    implements: [Threadabel]\n", "unknown_interface");
}

#[test]
fn the_standard_names_are_the_languages() {
    fails("  Line:\n", "  Schedulable:\n", "reserved_name");
    fails("object_types:\n", "capabilities:\n  mailbox:\n    meaning: \"Ours.\"\nobject_types:\n", "reserved_name");
}

#[test]
fn every_standard_interface_and_capability_is_written_in_the_language() {
    let (interfaces, capabilities) = sepia_ontology::load::standard();
    let names: Vec<&str> = interfaces.keys().map(String::as_str).collect();
    assert_eq!(names, ["Threadable", "FileContainer", "FileItem", "Schedulable", "BackupSnapshot"]);
    let names: Vec<&str> = capabilities.keys().map(String::as_str).collect();
    assert_eq!(names, ["mailbox", "blob_store", "calendar_store", "backup_store"]);
    for (name, c) in capabilities {
        assert!(!c.fills.is_empty() && c.fills.iter().all(|i| interfaces.contains_key(i)), "{name} fills {:?}", c.fills);
    }
}

// Capabilities

#[test]
fn a_file_asks_for_capabilities_by_name() {
    fails("needs_capability: [mailbox]", "needs_capability: [mailbx]", "unknown_capability");
    fails("optional_capability: [blob_store]", "optional_capability: [blob_store, mailbox]", "capability_twice");
    // Anyone can add one, as a named contract.
    let crm = changed(
        "needs_capability: [mailbox]\n",
        "needs_capability: [mailbox, crm]\ncapabilities:\n  crm:\n    meaning: \"Where the firm keeps its clients.\"\n    fills: [Threadable]\n    operations:\n      add_contact:\n        params:\n          email: { type: string }\n",
    );
    let outcome = compile(&inputs(&crm));
    assert!(outcome.ok, "{:#?}", outcome.errors);
    assert_eq!(outcome.model.unwrap()["capabilities"]["crm"]["operations"], serde_json::json!(["add_contact"]));
    refused(compile(&inputs(&crm.replace("fills: [Threadable]", "fills: [Contactable]"))), "unknown_interface");
    refused(compile(&inputs(&crm.replace("email: { type: string }", "email: { type: address }"))), "unknown_type");
    refused(compile(&inputs(&crm.replace("  crm:\n", "  CRM:\n").replace("[mailbox, crm]", "[mailbox, CRM]"))), "bad_name");
}

#[test]
fn a_system_that_meets_a_capability_offers_its_contract() {
    let with = |profile: String| compile(&Inputs { connectors: vec![("mailbox".into(), profile)], ..inputs(BASE) });
    refused(with(MAILBOX.replace("meets: [mailbox]", "meets: [mailbx]")), "unknown_capability");
    refused(with(MAILBOX.replace("  reply:\n", "  answer:\n")), "capability_operation_missing");
    refused(with(MAILBOX.replace("      in_reply_to: { type: string, required: false }\n", "")), "capability_param_mismatch");
    refused(with(MAILBOX.replace("      in_reply_to: { type: string, required: false }\n", "      in_reply_to: { type: string }\n")), "capability_param_mismatch");
    refused(with(MAILBOX.replace("      attach_finalized: { type: boolean, required: false }\n", "      attach_finalized: { type: boolean }\n")), "capability_param_mismatch");
    refused(with(MAILBOX.replace("      to: { type: string }\n      subject: { type: string }\n      text: { type: text }\n      attach", "      to: { type: text }\n      subject: { type: string }\n      text: { type: text }\n      attach")), "capability_param_mismatch");
    refused(with(MAILBOX.replacen("    returns:\n      message_id: { type: string }\n", "", 1)), "capability_return_missing");
}

// A source's level floor

#[test]
fn a_source_fills_nothing_below_its_floor() {
    let with = |bindings: String| compile(&Inputs { bindings: Some(bindings), ..inputs(BASE) });
    let outcome = with(BINDINGS.replace("level: internal", "level: confidential"));
    refused(outcome, "below_source_floor");
    let outcome = with(BINDINGS.replace("level: internal", "level: confidential"));
    let d = outcome.errors.iter().find(|d| d.code == "below_source_floor").unwrap();
    assert_eq!(d.path, "bindings.bindings[0].columns.path");
    assert!(d.fix.contains("confidential"), "{}", d.fix);
    // Raising what reading the types needs meets the floor.
    let raised = BASE.replace("level: internal", "level: confidential");
    let outcome = compile(&Inputs { bindings: Some(BINDINGS.replace("level: internal", "level: confidential")), ..inputs(&raised) });
    assert!(outcome.ok, "{:#?}", outcome.errors);
    refused(with(BINDINGS.replace("level: internal", "level: secret")), "unknown_level");
    refused(with(BINDINGS.replace("security: { level: internal }", "security: { lvl: internal }")), "unknown_key");
}
