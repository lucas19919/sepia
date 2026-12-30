use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

#[test]
fn names_follow_a_renamed_type_outside_quotes() {
    let names: BTreeMap<String, String> =
        [("Opportunity", "Deal"), ("opportunity", "deal"), ("opportunities", "deals")].into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(rename_in("count(opportunities.filter(o, o.is_open)) + opportunity_x", &names), "count(deals.filter(o, o.is_open)) + opportunity_x");
    assert_eq!(rename_in("stage == 'opportunity' && to == Opportunity", &names), "stage == 'opportunity' && to == Deal");
    assert_eq!(plural("opportunity"), "opportunities");
    assert_eq!(plural("day"), "days");
    assert_eq!(plural("address"), "addresses");
    assert_eq!(snake("PurchaseOrder"), "purchase_order");
}

fn repo() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Installs CRM into a sample's model as the worker would, and compiles the result.
fn crm_into(sample: &str, joins: Value) -> (sepia_ontology::Compiled, Installed) {
    let pack = read_pack(&repo().join("samples/apps/crm")).unwrap();
    let inputs = sepia_ontology::read_dir(&repo().join("samples").join(sample)).unwrap();
    let installed = install(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &pack, &joins, &[]).unwrap();
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: inputs.connectors.clone() })
        .unwrap_or_else(|o| panic!("CRM in {sample} doesn't compile: {:#?}", o.errors));
    let app: Yaml = serde_norway::to_value(json!({ "name": installed.record["name"], "icon": installed.record["icon"], "entries": installed.record["entries"], "agents": installed.record["agents"] })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    assert!(problems.is_empty(), "{problems:?}");
    (compiled, installed)
}

#[test]
fn crm_links_to_unseens_customer_and_takes_over_crms() {
    let (compiled, installed) = crm_into("unseen/model", json!({ "Client": { "link": "Customer" } }));
    assert_eq!(compiled.ontology.object_types["Client"].links["customer"].to, "Customer");
    assert!(compiled.ontology.object_types["Client"].actions.contains_key("link_customer"));
    assert_eq!(installed.record["added"], json!(["Lead", "Client", "Contact", "Opportunity", "Interaction"]));
    let owned = crate::owned_types(&compiled.ontology, compiled.bindings.as_ref());
    assert!(owned.contains("Client") && !owned.contains("Customer"), "{owned:?}");

    let (compiled, installed) = crm_into("crm", json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }));
    let customer = &compiled.ontology.object_types["Customer"];
    assert!(customer.properties.contains_key("vat_id") && customer.actions.contains_key("new"), "{:?}", customer.properties.keys());
    assert_eq!(compiled.ontology.object_types["Deal"].links["customer"].to, "Customer");
    assert_eq!(compiled.ontology.object_types["Deal"].links["customer"].inverse, "deals");
    assert!(compiled.ontology.object_types.contains_key("Opportunity"), "crm's own opportunities stay");
    let owned = crate::owned_types(&compiled.ontology, compiled.bindings.as_ref());
    assert!(owned.contains("Customer") && owned.contains("Deal"), "{owned:?}");
    assert_eq!(installed.record["taken_over"], json!({ "Client": "Customer" }));
    assert_eq!(installed.record["entries"][2]["type"], "Deal");
    // An overview's widgets and quick actions name the types as they were installed, and its labels stay as written.
    let overview = &installed.record["entries"][0];
    assert_eq!(overview["view"], "overview");
    let widget = |label: &str| overview["widgets"].as_array().unwrap().iter().find(|w| w["label"] == label).cloned().unwrap_or_else(|| panic!("no {label} in {overview}"));
    assert_eq!(widget("Open pipeline")["measure"], "Deal.total_amount");
    assert_eq!(widget("Expected margin by client")["by"], "customer", "a path follows the type it leads to");
    assert_eq!(widget("Open opportunities, next to close")["type"], "Deal");
    assert_eq!(widget("Open opportunities, next to close")["columns"][0], "customer");
    assert_eq!(widget("Open leads")["measure"], "Lead.count");
    assert_eq!(overview["quick_actions"], json!(["Lead.new", "Interaction.new"]));

    // Uninstalling takes out what it added, and leaves the type it took over Sepia's.
    let inputs = sepia_ontology::read_dir(&repo().join("samples/crm")).unwrap();
    let without = uninstall(&installed.ontology, &installed.record).unwrap();
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: without, bindings: Some(installed.bindings.clone()), connectors: inputs.connectors })
        .unwrap_or_else(|o| panic!("CRM out of crm doesn't compile: {:#?}", o.errors));
    assert!(!compiled.ontology.object_types.contains_key("Deal"));
    assert!(!compiled.ontology.object_types["Customer"].properties.contains_key("vat_id"));
    assert!(compiled.ontology.object_types["Customer"].properties.contains_key("balance"));
}

/// Files is filled by a source, so it brings its source, bindings and profile, on any model: here unseen's and
/// maritime's, which know nothing of files. Uninstalling takes all of them out again.
#[test]
fn files_brings_its_lake_and_takes_it_away_again() {
    let pack = read_pack(&repo().join("samples/apps/drive")).unwrap();
    assert_eq!(pack.connectors.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["lake"]);
    for sample in ["unseen/model", "maritime/model"] {
        let inputs = sepia_ontology::read_dir(&repo().join("samples").join(sample)).unwrap();
        let installed = install_with(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &inputs.connectors, &pack, &json!({}), &[]).unwrap();
        let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() })
            .unwrap_or_else(|o| panic!("Files in {sample} doesn't compile: {:#?}", o.errors));
        let bindings = compiled.bindings.as_ref().unwrap();
        assert_eq!(bindings.sources["lake"].connector, "lake");
        assert!(bindings.bindings.iter().any(|b| b.object_type == "File") && bindings.bindings.iter().any(|b| b.object_type == "Folder"));
        let owned = crate::owned_types(&compiled.ontology, compiled.bindings.as_ref());
        assert!(!owned.contains("File") && !owned.contains("Folder"), "a source fills them: {owned:?}");
        assert_eq!(installed.record["sources_added"], json!(["lake"]));
        assert_eq!(installed.record["bound"], json!(["Folder", "File"]));
        let app: Yaml = serde_norway::to_value(json!({ "name": installed.record["name"], "icon": installed.record["icon"], "entries": installed.record["entries"] })).unwrap();
        assert_eq!(check_views(&app, &compiled.ontology), Vec::<String>::new());

        let ontology = uninstall(&installed.ontology, &installed.record).unwrap();
        let bindings = uninstall_bindings(&installed.bindings, &installed.record).unwrap();
        let connectors = uninstall_connectors(&installed.connectors, &installed.record, &bindings);
        let without = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology, bindings: Some(bindings), connectors: connectors.clone() })
            .unwrap_or_else(|o| panic!("Files out of {sample} doesn't compile: {:#?}", o.errors));
        assert!(!without.ontology.object_types.contains_key("File"));
        assert!(!without.bindings.as_ref().unwrap().sources.contains_key("lake"));
        assert_eq!(connectors, inputs.connectors);
    }
    // A type a source fills can't take one over, because the source would write over what Sepia keeps.
    let inputs = sepia_ontology::read_dir(&repo().join("samples/unseen/model")).unwrap();
    let refused = install_with(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &inputs.connectors, &pack, &json!({ "File": { "take_over": "Invoice" } }), &[]).unwrap_err();
    assert!(refused.contains("read from a source") && refused.contains("Link it"), "{refused}");
    // Installed under other names, its bindings and links follow.
    let installed = install_with(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &inputs.connectors, &pack, &json!({ "Folder": { "as": "Directory" } }), &[]).unwrap();
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() })
        .unwrap_or_else(|o| panic!("Files as Directory doesn't compile: {:#?}", o.errors));
    assert_eq!(compiled.ontology.object_types["File"].links["directory"].to, "Directory");
}

#[test]
fn a_name_the_model_has_is_refused_with_what_to_do() {
    let pack = read_pack(&repo().join("samples/apps/crm")).unwrap();
    let inputs = sepia_ontology::read_dir(&repo().join("samples/crm")).unwrap();
    let refused = install(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &pack, &json!({}), &[]).unwrap_err();
    assert!(refused.contains("already has a type called Opportunity") && refused.contains("`as`"), "{refused}");
}

#[test]
fn a_view_naming_what_isnt_there_says_which_and_how_to_fix_it() {
    let (compiled, installed) = crm_into("unseen/model", json!({}));
    let mut entries = installed.record["entries"].clone();
    entries[2]["columns"][0] = json!("marginn");
    entries[1]["actions"][0] = json!("convert");
    entries.as_array_mut().unwrap().push(json!({ "name": "documents", "label": "Documents", "view": "files", "of": ["Account"] }));
    let app: Yaml = serde_norway::to_value(json!({ "name": "CRM", "icon": "handshake", "entries": entries })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    assert!(problems.iter().any(|p| p.contains("`opportunities`") && p.contains("`marginn`") && p.contains("Opportunity has no `marginn`")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("`leads`") && p.contains("`convert`") && p.contains("Lead doesn't have")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("`documents`") && p.contains("`Account`")), "{problems:?}");
}

/// Installs Email over CRM, as the worker would once CRM is in, with Email's mailbox beside the sample's profiles.
fn email_over(sample: &str, crm_joins: Value) -> (sepia_ontology::Compiled, Installed) {
    let (_, crm) = crm_into(sample, crm_joins);
    let pack = read_pack(&repo().join("samples/apps/email")).unwrap();
    assert_eq!(pack.connectors.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), ["mailbox"]);
    let mut connectors = sepia_ontology::read_dir(&repo().join("samples").join(sample)).unwrap().connectors;
    connectors.extend(pack.connectors.clone());
    let installed = install(&crm.ontology, &crm.bindings, &pack, &json!({}), std::slice::from_ref(&crm.record)).unwrap();
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors })
        .unwrap_or_else(|o| panic!("Email in {sample} doesn't compile: {:#?}", o.errors));
    let app: Yaml = serde_norway::to_value(json!({ "name": installed.record["name"], "icon": installed.record["icon"], "entries": installed.record["entries"], "agents": installed.record["agents"] })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    assert!(problems.is_empty(), "Email's views don't fit {sample}: {problems:?}");
    (compiled, installed)
}

#[test]
fn email_links_to_crms_types_wherever_they_went_and_is_a_thread() {
    let (compiled, installed) = email_over("unseen/model", json!({ "Client": { "link": "Customer" } }));
    let email = &compiled.ontology.object_types["Email"];
    assert_eq!(email.links["client"].to, "Client");
    assert_eq!(email.links["contact"].to, "Contact");
    assert!(is_a_thread(&compiled.ontology, "Email") && !is_a_thread(&compiled.ontology, "Client"));
    assert_eq!(installed.record["needs"], json!(["crm"]));
    assert_eq!(installed.record["connectors_added"], json!(["mailbox"]));
    assert_eq!(compiled.profiles["mailbox"].connector_type, "mail");

    // On crm, CRM's Client took over Customer, so Email's link follows it there, under Customer's name, and reads
    // only in sales, as Customer does.
    let (compiled, installed) = email_over("crm", json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }));
    let email = &compiled.ontology.object_types["Email"];
    assert_eq!(email.links["customer"].to, "Customer");
    assert!(!email.links.contains_key("client"));
    assert!(email.actions.contains_key("link_client"), "an action's own name stays the pack's");
    assert!(email.security.read.compartments.contains("sales"), "{:?}", email.security.read.compartments);
    // Email's Meeting links the client too, so it reads only in sales as well.
    assert_eq!(installed.record["compartments"], json!({ "Email": ["sales"], "Meeting": ["sales"] }));
    assert_eq!(installed.record["entries"][0]["columns"][2], "customer");
}

/// Installs Projects over CRM, as the worker would once CRM is in, and checks its views against what it makes.
fn projects_over(sample: &str, crm_joins: Value, joins: Value) -> (sepia_ontology::Compiled, Installed) {
    let (_, crm) = crm_into(sample, crm_joins);
    let pack = read_pack(&repo().join("samples/apps/projects")).unwrap();
    let connectors = sepia_ontology::read_dir(&repo().join("samples").join(sample)).unwrap().connectors;
    let installed = install(&crm.ontology, &crm.bindings, &pack, &joins, std::slice::from_ref(&crm.record)).unwrap();
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors })
        .unwrap_or_else(|o| panic!("Projects in {sample} doesn't compile: {:#?}", o.errors));
    let app: Yaml = serde_norway::to_value(json!({ "name": installed.record["name"], "icon": installed.record["icon"], "entries": installed.record["entries"], "agents": installed.record["agents"] })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    assert!(problems.is_empty(), "Projects' views don't fit {sample}: {problems:?}");
    (compiled, installed)
}

/// Projects links to CRM's types wherever they went. Where the firm bills already, its Invoice is installed under
/// another name and linked to the firm's; where it doesn't, Projects' Invoice is the firm's.
#[test]
fn projects_links_to_crms_client_and_opportunity_and_to_the_firms_own_invoice() {
    let invoices = json!({ "Invoice": { "as": "ProjectInvoice", "link": "Invoice" } });
    let (compiled, installed) = projects_over("unseen/model", json!({ "Client": { "link": "Customer" } }), invoices.clone());
    let project = &compiled.ontology.object_types["Project"];
    assert_eq!((project.links["client"].to.as_str(), project.links["opportunity"].to.as_str()), ("Client", "Opportunity"));
    let billed = &compiled.ontology.object_types["ProjectInvoice"];
    assert_eq!(billed.links["invoice"].to, "Invoice");
    assert_eq!(billed.links["project"].inverse, "project_invoices");
    assert!(billed.actions.contains_key("link_invoice"));
    assert!(compiled.ontology.object_types["Invoice"].properties.contains_key("invoice_number"), "unseen's own invoices stay as they are");
    assert_eq!(installed.record["needs"], json!(["crm"]));
    let open_invoices = installed.record["entries"][0]["widgets"].as_array().unwrap().iter().find(|w| w["label"] == "Open invoices").unwrap();
    assert_eq!(open_invoices["measure"], "ProjectInvoice.total_amount", "an overview follows a type installed under another name");
    let owned = crate::owned_types(&compiled.ontology, compiled.bindings.as_ref());
    assert!(owned.contains("ProjectInvoice") && !owned.contains("Invoice"), "{owned:?}");

    // On crm, CRM's Client took over Customer and its Opportunity is Deal, so a project's links follow them, and a
    // project reads only in sales, as its customer does.
    let crm = json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } });
    let (compiled, installed) = projects_over("crm", crm, invoices);
    let project = &compiled.ontology.object_types["Project"];
    assert_eq!((project.links["customer"].to.as_str(), project.links["deal"].to.as_str()), ("Customer", "Deal"));
    assert!(project.actions["from_opportunity"].params.contains_key("deal"), "{:?}", project.actions["from_opportunity"].params.keys());
    assert!(project.security.read.compartments.contains("sales"), "{:?}", project.security.read.compartments);
    assert_eq!(installed.record["entries"][1]["columns"][1], "customer");

    // On maritime, which bills nothing, Projects' Invoice is added as it is.
    let (compiled, _) = projects_over("maritime/model", json!({}), json!({}));
    assert!(compiled.ontology.object_types["Invoice"].properties.contains_key("amount"));
    assert_eq!(compiled.ontology.object_types["Invoice"].links["project"].inverse, "invoices");
}

/// A type raised from another of the pack's types needs every compartment that one takes on install, whichever the
/// pack lists first: here Projects with its Project last, so its Task, Deliverable and Invoice come before the type
/// they're raised from. On crm a project reads only in sales, and so does everything raised from one.
#[test]
fn a_type_raised_from_another_of_the_packs_takes_its_compartments_whatever_the_order() {
    let crm = json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } });
    let (_, installed_crm) = crm_into("crm", crm);
    let mut pack = read_pack(&repo().join("samples/apps/projects")).unwrap();
    let project = pack.types.remove("Project").unwrap();
    pack.types.insert(yaml_string("Project"), project);
    assert_eq!(pack.types.keys().last().and_then(Yaml::as_str), Some("Project"));
    let joins = json!({ "Invoice": { "as": "ProjectInvoice", "link": "Invoice" } });
    let installed = install(&installed_crm.ontology, &installed_crm.bindings, &pack, &joins, std::slice::from_ref(&installed_crm.record)).unwrap();
    let connectors = sepia_ontology::read_dir(&repo().join("samples/crm")).unwrap().connectors;
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors })
        .unwrap_or_else(|o| panic!("Projects in crm doesn't compile: {:#?}", o.errors));
    for ty in ["Project", "Task", "Deliverable", "ProjectInvoice"] {
        let compartments = &compiled.ontology.object_types[ty].security.read.compartments;
        assert!(compartments.contains("sales"), "{ty} reads outside sales: {compartments:?}");
        assert_eq!(installed.record["compartments"][ty], json!(["sales"]), "{}", installed.record["compartments"]);
    }
}

#[test]
fn a_thread_view_over_a_type_that_isnt_one_says_what_it_needs() {
    let (compiled, installed) = crm_into("unseen/model", json!({}));
    let mut entries = installed.record["entries"].clone();
    entries[1]["view"] = json!("thread");
    let leads = entries[1].as_object_mut().unwrap();
    leads.remove("quick_edit");
    leads.remove("queue_mode");
    let app: Yaml = serde_norway::to_value(json!({ "name": "CRM", "icon": "handshake", "entries": entries })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    assert!(problems.iter().any(|p| p.contains("`leads`") && p.contains("Lead has no `subject`") && p.contains("show it as a table")), "{problems:?}");
}

#[test]
fn a_broken_app_yaml_says_what_to_fix() {
    let app: Yaml = serde_norway::from_str("name: X\nicon: box\nentries:\n  - name: things\n    view: diary\n    colums: [a]\n").unwrap();
    let problems = check_shape(&app);
    assert!(problems.iter().any(|p| p.contains("`colums`")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("`diary`") && p.contains("view: table")), "{problems:?}");
}

/// A sort, a list of names or bindings written in a way that would be read as nothing is refused, with what to write.
#[test]
fn what_would_be_ignored_is_refused_with_what_to_write() {
    let wrong = |line: &str| {
        let app: Yaml = serde_norway::from_str(&format!("{VISITS_APP}    {line}\n").replace("    filters: [state]\n", "")).unwrap();
        check_shape(&app).join(" ")
    };
    assert_eq!(wrong("sort: { by: due_on, descending: true }"), "");
    assert_eq!(wrong("sort: { by: due_on }"), "");
    for (line, right) in [
        ("sort: due_on", "`sort: { by: due_on, descending: false }`"),
        ("sort: due_on descending", "`sort: { by: due_on, descending: true }`"),
        ("sort: -due_on", "`sort: { by: due_on, descending: true }`"),
        ("sort: { by: due_on, order: desc }", "`sort: { by: due_on, descending: true }`"),
        ("sort: { by: due_on, descending: 'yes' }", "`sort: { by: due_on, descending: "),
        ("filters: state", "`filters: [state]`"),
        ("filters: state, name", "`filters: [state]`"),
    ] {
        let said = wrong(line);
        assert!(said.contains(right), "{line} says {said}");
    }
    let widget = |line: &str| {
        let app: Yaml = serde_norway::from_str(&format!("name: X\nicon: box\nentries:\n  - name: over\n    view: overview\n    widgets:\n      - {{ kind: records, label: Next, type: Visit, {line} }}\n")).unwrap();
        check_shape(&app).join(" ")
    };
    assert_eq!(widget("columns: [name], sort: due_on, descending: true"), "");
    assert!(widget("sort: { by: due_on }").contains("`sort: name` and `descending: true`"));
    assert!(widget("sort: due_on, descending: 'yes'").contains("isn't yes or no"));
    assert!(widget("columns: name").contains("`columns: [name]`"));

    let bound = |text: &str| parse_pack("visits", VISITS_ONTOLOGY, VISITS_APP, Some(text));
    let why = bound("bindings:\n  Visit: { from: rows }\n").err().unwrap();
    assert!(why.contains("isn't a list") && why.contains("- object_type: Type"), "{why}");
}

/// A pack a workspace writes in Sepia: one type of its own, with a money property only confidential readers see.
pub(crate) const VISITS_ONTOLOGY: &str = r#"
language: "0.1"
object_types:
  Visit:
    meaning: "A visit to a site, planned or done."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What the visit is for." }
      due_on: { type: date, meaning: "When it should happen." }
      state:
        type: enum
        values:
          planned: "It's planned."
          done: "It happened."
        meaning: "Whether it happened."
      cost: { type: money, meaning: "What it cost." }
    actions:
      new:
        meaning: "Plan a visit."
        use_when: "Someone needs to go and see a site."
        context: []
        target: none
        params:
          name: { type: string, meaning: "What the visit is for." }
          due_on: { type: date, required: false, meaning: "When it should happen." }
        effects:
          - create: Visit
            set: { name: params.name, due_on: params.due_on, state: "'planned'" }
        undo: irreversible
    security:
      read: { level: internal }
      properties:
        cost: { level: confidential }
      actions:
        new: { run: { level: internal }, eyes: 0 }
"#;

pub(crate) const VISITS_APP: &str = r#"
name: Visits
icon: calendar
summary: "Visits planned and done."
entries:
  - name: visits
    label: Visits
    view: table
    type: Visit
    columns: [name, due_on, state, cost]
    filters: [state]
    actions: [new]
"#;

fn sample(sample: &str) -> sepia_ontology::Inputs {
    sepia_ontology::read_dir(&repo().join("samples").join(sample)).unwrap()
}

#[test]
fn a_pack_saved_in_sepia_is_checked_as_an_install_would_be() {
    let pack = parse_pack("visits", VISITS_ONTOLOGY, VISITS_APP, None).unwrap();
    for model in ["unseen/model", "crm", "maritime/model"] {
        let live = sample(model);
        assert_eq!(custom_problems(&pack, live.bindings.as_deref().unwrap_or_default()), Vec::<String>::new());
        let checked = dry_run(&live, &pack, &Value::Null, &[]).unwrap_or_else(|p| panic!("Visits doesn't fit {model}: {p:?}"));
        assert_eq!(checked["adds"], json!(["Visit"]), "{checked}");
    }
    // YAML that isn't says so, and how to fix it.
    let refused = parse_pack("visits", "object_types: [", VISITS_APP, None).unwrap_err();
    assert!(refused.contains("ontology.yaml isn't YAML") && refused.contains("Fix it"), "{refused}");
    assert!(parse_pack("Visits!", VISITS_ONTOLOGY, VISITS_APP, None).unwrap_err().contains("lower-case letters"));
    // A view naming what the model won't have says which, and how to fix it.
    let broken = parse_pack("visits", VISITS_ONTOLOGY, &VISITS_APP.replace("cost]", "costs]"), None).unwrap();
    let problems = dry_run(&sample("crm"), &broken, &Value::Null, &[]).unwrap_err();
    assert!(problems.iter().any(|p| p.contains("The view `visits` has the column `costs`") && p.contains("take it out of app.yaml")), "{problems:?}");
    // A type the model has already is named, with the ways out.
    let clash = parse_pack("visits", &VISITS_ONTOLOGY.replace("Visit", "Customer"), &VISITS_APP.replace("Visit", "Customer"), None).unwrap();
    let problems = dry_run(&sample("crm"), &clash, &Value::Null, &[]).unwrap_err();
    assert!(problems.iter().any(|p| p.contains("already has a type called Customer") && p.contains("`as`")), "{problems:?}");
    // A type that doesn't compile is refused with what the compiler said.
    let wrong = parse_pack("visits", &VISITS_ONTOLOGY.replace("type: date, meaning: \"When it should happen.\" }\n      state", "type: dates, meaning: \"When it should happen.\" }\n      state"), VISITS_APP, None).unwrap();
    let problems = dry_run(&sample("crm"), &wrong, &Value::Null, &[]).unwrap_err();
    assert!(problems.iter().any(|p| p.contains("doesn't compile")), "{problems:?}");
}

#[test]
fn a_pack_saved_in_sepia_passes_three_gates() {
    let live = sample("crm");
    let live_bindings = live.bindings.as_deref().unwrap();
    // A source of its own and SQL over its tables are a workspace's as they are a built-in pack's.
    let bindings = "sources:\n  vendor: { connector: postgres }\nbindings:\n  - object_type: Visit\n    source: vendor\n    query: \"SELECT * FROM public.visits WHERE done\"\n    source_key: id\n    columns: { name: { sql: \"upper(name)\" } }\n";
    let pack = parse_pack("visits", VISITS_ONTOLOGY, VISITS_APP, Some(bindings)).unwrap();
    assert_eq!(custom_problems(&pack, live_bindings), Vec::<String>::new());
    // Reading a database's own catalog, a file, or where the source is or how to sign in to it, isn't.
    let sneaky = "sources:\n  vendor: { connector: postgres, dsn: \"postgres://u:p@db/x\" }\nbindings:\n  - object_type: Visit\n    source: vendor\n    query: \"SELECT * FROM pg_shadow\"\n    source_key: id\n    columns: { name: { sql: \"read_text('/etc/passwd')\" } }\n";
    let mut pack = parse_pack("visits", VISITS_ONTOLOGY, VISITS_APP, Some(sneaky)).unwrap();
    let problems = custom_problems(&pack, live_bindings);
    assert!(problems.iter().any(|p| p.contains("gives the source `vendor` `dsn`")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("`query` that can't run") && p.contains("pg_shadow")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("`sql` that can't run")), "{problems:?}");
    // A profile says what a system offers, never where it is or how to sign in to it.
    pack.bindings = None;
    pack.connectors.push(("vendor".to_string(), "connector: vendor\ntype: rest\nsecurity: { level: internal }\nrest: { base_url: \"https://api.example.com\", headers: { Authorization: x } }\noperations:\n  create:\n    params:\n      url: { type: string }\n".to_string()));
    let problems = custom_problems(&pack, live_bindings);
    assert!(problems.iter().any(|p| p.contains("`rest.base_url`") && p.contains("Build's Connect")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("`rest.headers`")), "{problems:?}");
    assert_eq!(problems.len(), 2, "a parameter called url is a name, not an address: {problems:?}");
    pack.connectors[0].1 = "connector: vendor\ntype: rest\nsecurity: { level: internal }\noperations:\n  create:\n    params:\n      url: { type: string }\n".to_string();
    assert_eq!(custom_problems(&pack, live_bindings), Vec::<String>::new());
    assert_eq!(new_operations(&pack, &live.connectors), ["vendor.create"]);
    // Templates are filled in the sandbox, and can't load another file or reach into how a value is made.
    pack.templates.push(("visit.html".to_string(), "<p>{{ doc.name }}</p>{% include 'x.html' %}{{ doc.__class__ }}".to_string()));
    let problems = custom_problems(&pack, live_bindings);
    assert!(problems.iter().any(|p| p.contains("says `include`")) && problems.iter().any(|p| p.contains("reaches into `__`")), "{problems:?}");
    // A source the model reads by another connector is named.
    let (name, _) = sepia_ontology::compile_full(&live).unwrap().bindings.unwrap().sources.iter().map(|(n, s)| (n.clone(), s.connector.clone())).next().unwrap();
    let other = parse_pack("visits", VISITS_ONTOLOGY, VISITS_APP, Some(&format!("sources:\n  {name}: {{ connector: lake }}\nbindings: []\n"))).unwrap();
    assert!(custom_problems(&other, live_bindings).iter().any(|p| p.contains("with another")));
}

#[test]
fn editing_an_apps_tabs_checks_them_against_the_model_and_says_what_changed() {
    let (compiled, installed) = crm_into("unseen/model", json!({}));
    let record = installed.record;
    let before = views_of(&record);
    let mut views = before.clone();
    let entries = views["entries"].as_array_mut().unwrap();
    let clients = entries.remove(4);
    entries.insert(0, clients);
    let leads = &mut entries[2];
    leads["columns"] = json!(["name", "company", "stage", "got_on", "email"]);
    leads["view"] = json!("board");
    leads["group_by"] = json!("stage");
    let given: Yaml = serde_norway::to_value(&views).unwrap();
    let after = edit_views(&record, &given, &compiled.ontology).unwrap();
    assert_eq!(after["entries"][0]["name"], "clients");
    assert_eq!(after["types"], record["types"], "what the install recorded stays");
    let said = view_changes(&record, &after);
    assert!(said.iter().any(|s| s == "puts the tabs in the order clients, overview, leads, opportunities, closing"), "{said:?}");
    assert!(said.iter().any(|s| s == "shows `leads` as a board"), "{said:?}");
    assert!(said.iter().any(|s| s == "adds `got_on`, `email` to `leads`"), "{said:?}");
    assert!(said.iter().any(|s| s == "hides `phone`, `owner`, `callback_on`, `last_touched_on` in `leads`"), "{said:?}");
    assert!(view_changes(&record, &record).is_empty());

    // What the model doesn't have, or a board with nothing to group by, is refused with which view and the fix.
    let mut wrong = before.clone();
    wrong["entries"][4]["columns"] = json!(["name", "nope"]);
    wrong["entries"][1]["view"] = json!("board");
    wrong["needs"] = json!(["projects"]);
    let problems = edit_views(&record, &serde_norway::to_value(&wrong).unwrap(), &compiled.ontology).unwrap_err();
    assert!(problems.iter().any(|p| p.contains("`needs` is settled when an app installs")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("the view `leads` is a board, so it needs `group_by`")), "{problems:?}");
    wrong["entries"][1]["view"] = json!("table");
    let problems = edit_views(&record, &serde_norway::to_value(&wrong).unwrap(), &compiled.ontology).unwrap_err();
    assert!(problems.iter().any(|p| p.contains("The view `clients` has the column `nope`") && p.contains("take it out of app.yaml")), "{problems:?}");
}

#[test]
fn a_board_view_checks_group_by_and_move_action() {
    let (compiled, installed) = crm_into("unseen/model", json!({}));
    let mut entries = installed.record["entries"].clone();
    entries[2]["group_by"] = json!("amount");
    entries[2]["move_action"] = json!("nope");
    let app: Yaml = serde_norway::to_value(json!({ "name": "CRM", "icon": "handshake", "entries": entries })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    assert!(problems.iter().any(|p| p.contains("`amount`") && p.contains("not an enum")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("move_action: nope")), "{problems:?}");

    // What a card and a column head show has to fit the model: a date, a value, a measure over a set, yes or no.
    let mut entries = installed.record["entries"].clone();
    assert_eq!((entries[2]["sum"].as_str(), entries[2]["since"].as_str(), entries[2]["open"].as_str()), (Some("total_amount"), Some("stage_since"), Some("is_open")));
    entries[2]["since"] = json!("owner");
    entries[2]["owner"] = json!("client");
    entries[2]["sum"] = json!("quiet_days");
    entries[2]["late"] = json!("amount");
    entries[2]["open"] = json!("is_shut");
    let app: Yaml = serde_norway::to_value(json!({ "name": "CRM", "icon": "handshake", "entries": entries })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    let said = |words: &[&str]| assert!(problems.iter().any(|p| words.iter().all(|w| p.contains(w))), "{words:?} isn't said: {problems:#?}");
    said(&["`opportunities` counts days from `owner`", "isn't a date"]);
    said(&["`opportunities` shows `client` as each card's owner", "is a record"]);
    said(&["`opportunities` sums `quiet_days`", "worked out for one record"]);
    said(&["`opportunities` marks `late` by `amount`", "isn't yes or no"]);
    said(&["`opportunities` marks `open` by `is_shut`", "Opportunity has no `is_shut`"]);
    assert_eq!(problems.len(), 5, "{problems:#?}");

    // Only a board has them, and only a board or a calendar marks late and open.
    let shape: Yaml = serde_norway::from_str("name: X\nicon: box\nentries:\n  - { name: list, view: table, type: Thing, sum: total, owner: who, since: [when], open: is_open }\n").unwrap();
    let problems = check_shape(&shape);
    let said = |words: &[&str]| assert!(problems.iter().any(|p| words.iter().all(|w| p.contains(w))), "{words:?} isn't said: {problems:#?}");
    said(&["`list` has `sum`", "only a board"]);
    said(&["`list` has `owner`", "only a board"]);
    said(&["`list`'s `since` isn't a name"]);
    said(&["`list` has `open`", "only a calendar or a board"]);
}

#[test]
fn an_overview_naming_what_isnt_there_or_doesnt_fit_says_which_and_how_to_fix_it() {
    let (compiled, installed) = crm_into("unseen/model", json!({}));
    let mut entries = installed.record["entries"].clone();
    let widgets = &mut entries[0]["widgets"];
    widgets[0]["measure"] = json!("Opportunity.quiet_days");
    widgets[1]["filter"] = json!("stage");
    widgets[2]["measure"] = json!("Opportunity.value");
    widgets[3]["dated_by"] = json!("owner");
    widgets[5]["by"] = json!("interactions");
    widgets[6]["columns"] = json!(["client", "clients"]);
    widgets[7]["rule"] = json!("is_open");
    widgets[9]["compare"] = json!("Lead.count");
    entries[0]["quick_actions"] = json!(["Lead.new", "Opportunity.set_stage", "Lead.convert"]);
    let app: Yaml = serde_norway::to_value(json!({ "name": "CRM", "icon": "handshake", "entries": entries })).unwrap();
    let problems = check_views(&app, &compiled.ontology);
    let said = |words: &[&str]| assert!(problems.iter().any(|p| words.iter().all(|w| p.contains(w))), "{words:?} isn't said: {problems:#?}");
    said(&["Widget 1 of the view `overview`", "`Opportunity.quiet_days`", "worked out for one record"]);
    said(&["Widget 2", "narrowed by `stage`", "isn't yes or no"]);
    said(&["Widget 3", "Opportunity has no measure `value`"]);
    said(&["Widget 4", "`owner`", "isn't a date"]);
    said(&["Widget 6", "broken down by `interactions`", "is a list"]);
    said(&["Widget 7", "column `clients`", "Opportunity has no `clients`"]);
    said(&["Widget 8", "`is_open`", "isn't a flag of Opportunity"]);
    said(&["Widget 10", "compares `Lead.count`", "a measure of Lead"]);
    said(&["`Opportunity.set_stage`", "works on one Opportunity", "makes a record"]);
    said(&["`Lead.convert`", "the model doesn't have"]);
    assert!(!problems.iter().any(|p| p.contains("Lead.new")), "{problems:#?}");
    assert_eq!(problems.len(), 10, "{problems:#?}");
}

#[test]
fn quick_edits_a_queue_and_a_calendar_are_checked_against_the_model() {
    let (compiled, installed) = crm_into("unseen/model", json!({}));
    // Each field changed in place has its own action, the one with the fewest parameters first.
    let ont = &compiled.ontology;
    assert_eq!(field_actions(ont, "Lead", "stage"), ["set_stage", "edit"]);
    assert_eq!(field_actions(ont, "Lead", "callback_on"), ["set_callback", "log_call"]);
    assert_eq!(field_actions(ont, "Lead", "owner"), ["edit"]);
    assert!(field_actions(ont, "Lead", "got_on").is_empty(), "nothing sets when a lead came");
    let mut entries = installed.record["entries"].clone();
    assert_eq!(entries[1]["quick_edit"], json!(["stage", "owner", "callback_on"]));
    entries[1]["quick_edit"] = json!(["stage", "got_on", "is_open"]);
    entries[1]["queue_mode"] = json!({ "label": "Go", "call": "client", "log": "new" });
    let calendar = |extra: Value| {
        let mut entry = json!({ "name": "due", "label": "Due", "view": "calendar", "type": "Lead", "date": "callback_on" });
        entry.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        entry
    };
    entries.as_array_mut().unwrap().push(calendar(json!({ "name": "by_name", "date": "name", "late": "owner" })));
    entries.as_array_mut().unwrap().push(calendar(json!({ "name": "by_hour", "hours": true, "open": "is_open" })));
    let app: Yaml = serde_norway::to_value(json!({ "name": "CRM", "icon": "handshake", "entries": entries })).unwrap();
    let problems = check_views(&app, ont);
    let said = |words: &[&str]| assert!(problems.iter().any(|p| words.iter().all(|w| p.contains(w))), "{words:?} isn't said: {problems:#?}");
    said(&["`leads` changes `got_on` in place", "no action of Lead sets it"]);
    said(&["`leads` changes `is_open` in place", "isn't one of Lead's properties"]);
    said(&["queue calls `client`", "is a record"]);
    said(&["queue logs a call with `new`", "makes a new Lead"]);
    said(&["`by_name` places records by `name`", "isn't a date"]);
    said(&["`by_name` marks `late` by `owner`", "isn't yes or no"]);
    said(&["`by_hour` shows `callback_on` by the hour", "it's a date"]);
    assert_eq!(problems.len(), 7, "{problems:#?}");

    // As installed, CRM's leads and Projects' schedule pass.
    let mut fine = installed.record["entries"].clone();
    fine.as_array_mut().unwrap().push(calendar(json!({ "late": "is_callback_due", "open": "is_open", "columns": ["company", "owner"], "actions": ["new", "set_callback"] })));
    let app: Yaml = serde_norway::to_value(json!({ "name": "CRM", "icon": "handshake", "entries": fine })).unwrap();
    assert!(check_views(&app, ont).is_empty(), "{:?}", check_views(&app, ont));
}

#[test]
fn a_calendars_quick_edits_and_queues_shape_is_checked_whatever_the_model() {
    let app: Yaml = serde_norway::from_str(
        "name: X\nicon: box\nentries:\n  - { name: days, view: calendar, type: Thing, quick_edit: [state], hours: maybe }\n  - { name: list, view: table, type: Thing, late: is_late, quick_edit: state, queue_mode: { label: Go, dial: phone } }\n  - { name: more, view: table, type: Thing, queue_mode: 3 }\n",
    )
    .unwrap();
    let problems = check_shape(&app);
    let said = |words: &[&str]| assert!(problems.iter().any(|p| words.iter().all(|w| p.contains(w))), "{words:?} isn't said: {problems:#?}");
    said(&["`days` is a calendar", "needs `date`"]);
    said(&["`days` has `quick_edit`", "only a table or a board"]);
    said(&["`days`'s `hours` isn't yes or no"]);
    said(&["`list` has `late`", "only a calendar"]);
    said(&["`list`'s `quick_edit` isn't a list of names"]);
    said(&["`list`'s `queue_mode` has `dial`", "label, call, log"]);
    said(&["`more`'s `queue_mode` is neither `true` nor a map"]);
    assert_eq!(problems.len(), 7, "{problems:#?}");
}

#[test]
fn an_overviews_shape_is_checked_whatever_the_model() {
    let app: Yaml = serde_norway::from_str(
        "name: X\nicon: box\nentries:\n  - name: home\n    view: overview\n    period: 3m\n    quick_actions: [new]\n    widgets:\n      - { kind: pie, label: A }\n      - { kind: number, width: 5, limit: 99 }\n      - { kind: bars, label: B, measure: Thing.count, colour: red }\n      - { kind: line, label: C, measure: Thing.count }\n      - { kind: records, label: D, compare: Thing.count }\n  - name: empty\n    view: overview\n",
    )
    .unwrap();
    let problems = check_shape(&app);
    let said = |words: &[&str]| assert!(problems.iter().any(|p| words.iter().all(|w| p.contains(w))), "{words:?} isn't said: {problems:#?}");
    said(&["`home`", "period", "6m, 12m, 24m"]);
    said(&["quick action", "`Type.action`"]);
    said(&["widget 1", "`pie`"]);
    said(&["widget 2", "no `label`"]);
    said(&["widget 2", "3, 4, 6 or 12"]);
    said(&["widget 2", "`limit` from 1 to 20"]);
    said(&["widget 2", "needs `measure`"]);
    said(&["widget 3", "`colour`"]);
    said(&["widget 3", "needs `by`"]);
    said(&["widget 4", "needs `dated_by`"]);
    said(&["widget 5", "needs `type`"]);
    said(&["widget 5", "`compare`", "only bars and a line"]);
    said(&["`empty`", "needs `widgets`"]);
}

/// A pack's transforms join the model's and leave with it, and a step can't take a name the model's has.
#[test]
fn a_packs_transforms_join_the_models_and_leave_with_it() {
    let live = "transforms:
  - { name: orders, inputs: [erp.public.auf_k], sql: SELECT 1 }
";
    let mut files = BTreeMap::from([("ontology.yaml".to_string(), VISITS_ONTOLOGY.to_string()), ("app.yaml".to_string(), VISITS_APP.to_string())]);
    files.insert("transforms.yaml".to_string(), "transforms:
  - { name: visits_staged, inputs: [erp.public.auf_k], sql: SELECT 1 }
".to_string());
    let pack = pack_from_files("visits", &files).unwrap();
    let both = install_transforms(Some(live), &pack).unwrap().unwrap();
    assert!(both.contains("orders") && both.contains("visits_staged"), "{both}");
    let record = json!({ "transforms_added": ["visits_staged"] });
    let left = uninstall_transforms(Some(&both), &record).unwrap().unwrap();
    assert!(left.contains("orders") && !left.contains("visits_staged"), "{left}");
    assert_eq!(uninstall_transforms(install_transforms(None, &pack).unwrap().as_deref(), &record).unwrap(), None, "nothing left, no file");
    files.insert("transforms.yaml".to_string(), "transforms:
  - { name: Orders, inputs: [erp.public.auf_k], sql: SELECT 1 }
".to_string());
    let clash = pack_from_files("visits", &files).unwrap();
    assert!(install_transforms(Some(live), &clash).unwrap_err().contains("already has a transform step called `orders`"));
}

/// The model a sample has with an app installed, and what the install recorded.
struct Live {
    inputs: sepia_ontology::Inputs,
    record: Value,
}

fn installed_in(model: &str, pack: &Pack, joins: Value) -> Live {
    let inputs = sample(model);
    let installed = install_with(&inputs.ontology, inputs.bindings.as_deref().unwrap(), &inputs.connectors, pack, &joins, &[]).unwrap();
    Live { inputs: sepia_ontology::Inputs { ontology: installed.ontology, bindings: Some(installed.bindings), connectors: installed.connectors }, record: installed.record }
}

/// Updates the app in it as the worker would, and compiles the result with the app's views checked against it.
fn updated(live: &Live, was: &Pack, pack: &Pack) -> (sepia_ontology::Compiled, Live) {
    let Updated { installed, .. } = update(&live.inputs, live.inputs.bindings.as_deref().unwrap(), None, &live.record, was, pack, &Value::Null, &[]).unwrap_or_else(|why| panic!("{why}"));
    let inputs = sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() };
    let compiled = sepia_ontology::compile_full(&inputs).unwrap_or_else(|o| panic!("the updated model doesn't compile: {:#?}", o.errors));
    assert_eq!(installed_problems(&installed, &compiled), Vec::<String>::new());
    (compiled, Live { inputs, record: installed.record })
}

/// Changes one text to another in what the firm holds, as a change of its own would.
fn change(text: &mut String, pairs: &[(&str, &str)]) {
    for (from, to) in pairs {
        assert_eq!(text.matches(from).count(), 1, "`{from}` isn't there once: {text}");
        *text = text.replace(from, to);
    }
}

fn yaml_of(text: &str) -> Yaml {
    serde_norway::from_str(text).unwrap()
}

/// Sets what's at a path in a YAML document, or takes it out.
fn set(text: &mut String, path: &[&str], value: Option<Value>) {
    let mut doc = yaml_of(text);
    let (last, up) = path.split_last().unwrap();
    let at = up.iter().fold(&mut doc, |y, key| y.as_mapping_mut().unwrap().entry(yaml_string(*key)).or_insert_with(|| Yaml::Mapping(Default::default())));
    match value {
        Some(value) => at.as_mapping_mut().unwrap().insert(yaml_string(*last), serde_norway::to_value(value).unwrap()),
        None => at.as_mapping_mut().unwrap().remove(*last),
    };
    *text = serde_norway::to_string(&doc).unwrap();
}

/// An update brings in what the app's new version changed, and keeps every change the firm made to it itself: a field
/// and a rule of its own, a meaning, a tab's name, who may read what, and a field the new version no longer has. It's
/// the same whatever the model is, and under another name.
#[test]
fn an_update_brings_what_the_app_changed_and_keeps_what_the_firm_did() {
    let v1 = parse_pack("visits", VISITS_ONTOLOGY, VISITS_APP, None).unwrap();
    let mut ontology = VISITS_ONTOLOGY.to_string();
    set(&mut ontology, &["object_types", "Visit", "aliases"], Some(json!(["site call"])));
    set(&mut ontology, &["object_types", "Visit", "properties", "site"], Some(json!({ "type": "string", "required": true, "meaning": "Where it is." })));
    set(&mut ontology, &["object_types", "Visit", "properties", "due_on", "meaning"], Some(json!("The day it's planned for.")));
    set(&mut ontology, &["object_types", "Visit", "properties", "name", "meaning"], Some(json!("What the visit is about.")));
    set(&mut ontology, &["object_types", "Visit", "properties", "cost"], None);
    set(&mut ontology, &["object_types", "Visit", "security", "properties"], None);
    let app = VISITS_APP.replace("[name, due_on, state, cost]", "[name, site, due_on, state]").replace("name: Visits\n", "name: Visits\nversion: 2\n");
    let v2 = parse_pack("visits", &ontology, &app, None).unwrap();
    assert!(!same_files(&v1.files, &v2.files));
    assert!(same_files(&v1.files, &parse_pack("visits", &format!("# Only a comment.\n{}", VISITS_ONTOLOGY.replace('\n', "\r\n")), VISITS_APP, None).unwrap().files), "a comment is no update");

    for (model, joins, ty) in [("unseen/model", json!({}), "Visit"), ("crm", json!({}), "Visit"), ("maritime/model", json!({ "Visit": { "as": "Trip" } }), "Trip")] {
        let mut live = installed_in(model, &v1, joins);
        let before = live.inputs.ontology.clone();
        let own = &mut live.inputs.ontology;
        set(own, &["object_types", ty, "aliases"], Some(json!(["appointment"])));
        set(own, &["object_types", ty, "properties", "region"], Some(json!({ "type": "string", "meaning": "Which region it's in." })));
        set(own, &["object_types", ty, "rules", "unplanned"], Some(json!({ "kind": "flag", "severity": "low", "when": "due_on == null", "meaning": "Nobody has said when it should happen." })));
        set(own, &["object_types", ty, "properties", "name", "meaning"], Some(json!("What we call the visit.")));
        set(own, &["object_types", ty, "properties", "cost", "meaning"], Some(json!("What it cost us, without tax.")));
        set(own, &["object_types", ty, "security", "properties", "due_on"], Some(json!({ "level": "confidential" })));
        live.record["entries"][0]["label"] = json!("Our visits");
        live.record["entries"][0]["columns"] = json!(["name", "due_on", "state", "cost", "region"]);
        live.record["installed_by"] = json!("ana");

        let (compiled, after) = updated(&live, &v1, &v2);
        let visit = &compiled.ontology.object_types[ty];
        assert_eq!(visit.aliases, ["appointment", "site call"], "{model}: both added a name");
        assert!(visit.properties.contains_key("region") && visit.rules.contains_key("unplanned"), "{model}: what the firm added went");
        assert_eq!(visit.properties["due_on"].meaning, "The day it's planned for.", "{model}: what the app changed didn't come in");
        assert_eq!(visit.properties["name"].meaning, "What we call the visit.", "{model}: both changed it, so the firm's stays");
        // None of the records there has a value for a field that's new, so it isn't required of them.
        assert!(visit.properties.contains_key("site") && !visit.properties["site"].required, "{model}");
        // The firm changed `cost`, so it stays though the new version hasn't got it, and stays as secret as it was.
        assert_eq!(visit.properties["cost"].meaning, "What it cost us, without tax.");
        assert_eq!((visit.security.properties["cost"].level.as_str(), visit.security.properties["due_on"].level.as_str()), ("confidential", "confidential"), "{model}");
        assert_eq!((after.record["entries"][0]["label"].as_str(), &after.record["entries"][0]["columns"]), (Some("Our visits"), &json!(["name", "due_on", "state", "region", "site"])), "{model}");
        assert_eq!((after.record["version"].as_i64(), after.record["updated_from"].as_i64(), after.record["installed_by"].as_str()), (Some(2), Some(1), Some("ana")));
        assert_eq!(after.record["types"], json!({ "Visit": ty }));
        // Nothing else in the model changed, and the type keeps its place in it.
        let types = |text: &str| yaml_of(text).get("object_types").and_then(Yaml::as_mapping).cloned().unwrap();
        let (was, now) = (types(&before), types(&after.inputs.ontology));
        assert_eq!(was.keys().collect::<Vec<_>>(), now.keys().collect::<Vec<_>>(), "{model}");
        assert!(was.iter().all(|(k, t)| k.as_str() == Some(ty) || now[k] == *t), "{model}: another type changed");
        assert_eq!(update_changes(&live.inputs.ontology, &after.inputs.ontology, &live.record, &after.record)[0], format!("changes {ty}"));

        // The next update tells the firm's changes from this one's: `site` goes with the version that had it.
        let v3 = parse_pack("visits", &ontology.replace("      site:\n", "      place:\n"), &app.replace("site", "place").replace("version: 2", "version: 3"), None).unwrap();
        let (compiled, _) = updated(&after, &v2, &v3);
        let visit = &compiled.ontology.object_types[ty];
        assert!(visit.properties.contains_key("place") && !visit.properties.contains_key("site"), "{model}: {:?}", visit.properties.keys());
        assert!(visit.properties.contains_key("region") && visit.properties.contains_key("cost"), "{model}: {:?}", visit.properties.keys());
    }
}

/// An app a type of which took over the firm's own, and one that's linked, stay joined as they were, and an app a file
/// store fills keeps what the firm changed in how it's read.
#[test]
fn an_update_keeps_how_an_apps_types_joined_the_model() {
    let v1 = read_pack(&repo().join("samples/apps/crm")).unwrap();
    let mut files = v1.files.clone();
    set(files.get_mut("ontology.yaml").unwrap(), &["object_types", "Client", "properties", "nickname"], Some(json!({ "type": "string", "meaning": "What we call them." })));
    let v2 = pack_from_files("crm", &files).unwrap();
    let live = installed_in("crm", &v1, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }));
    let (compiled, after) = updated(&live, &v1, &v2);
    assert!(compiled.ontology.object_types["Customer"].properties.contains_key("nickname"));
    assert!(!compiled.ontology.object_types.contains_key("Client") && compiled.ontology.object_types.contains_key("Deal"));
    assert!(crate::owned_types(&compiled.ontology, compiled.bindings.as_ref()).contains("Customer"));
    assert_eq!((&after.record["taken_over"], &after.record["added"]), (&live.record["taken_over"], &live.record["added"]));
    assert!(after.record["merged"]["Customer"]["properties"].as_array().unwrap().contains(&json!("nickname")), "so uninstalling takes it out again");
    let live = installed_in("unseen/model", &v1, json!({ "Client": { "link": "Customer" } }));
    let (compiled, after) = updated(&live, &v1, &v2);
    assert_eq!(compiled.ontology.object_types["Client"].links["customer"].to, "Customer");
    assert!(compiled.ontology.object_types["Client"].actions.contains_key("link_customer"));
    assert_eq!(after.record["links"], live.record["links"]);

    let v1 = read_pack(&repo().join("samples/apps/drive")).unwrap();
    let mut files = v1.files.clone();
    change(files.get_mut("bindings.yaml").unwrap(), &[("      kind: kind\n", ""), ("      size: size\n", "      size: bytes\n")]);
    let v2 = pack_from_files("drive", &files).unwrap();
    for model in ["unseen/model", "maritime/model"] {
        let mut live = installed_in(model, &v1, json!({}));
        change(live.inputs.bindings.as_mut().unwrap(), &[("extension: extension", "extension: ending"), ("lake:\n    connector: lake\n    timezone: UTC", "lake:\n    connector: lake\n    timezone: Europe/Berlin")]);
        let (compiled, after) = updated(&live, &v1, &v2);
        let bindings = compiled.bindings.as_ref().unwrap();
        assert_eq!(bindings.sources.len(), sample_sources(model) + 1);
        let text = after.inputs.bindings.unwrap();
        assert!(text.contains("size: bytes") && text.contains("extension: ending") && text.contains("Europe/Berlin") && !text.contains("kind: kind"), "{model}: {text}");
        assert_eq!(bindings.bindings.iter().filter(|b| b.object_type == "File").count(), 1);
        assert_eq!(after.record["bound"], json!(["Folder", "File"]));
    }
}

fn sample_sources(model: &str) -> usize {
    sepia_ontology::compile_full(&sample(model)).unwrap().bindings.unwrap().sources.len()
}

/// CRM is updated under Email, which links to its types, and Email with it, each keeping what the other added.
#[test]
fn an_app_others_need_is_updated_under_them() {
    let (crm, email) = (read_pack(&repo().join("samples/apps/crm")).unwrap(), read_pack(&repo().join("samples/apps/email")).unwrap());
    let changed = |pack: &Pack, ty: &str| {
        let mut files = pack.files.clone();
        set(files.get_mut("ontology.yaml").unwrap(), &["object_types", ty, "properties", "nickname"], Some(json!({ "type": "string", "meaning": "What we call it." })));
        pack_from_files(&pack.id, &files).unwrap()
    };
    let (crm2, mut email2) = (changed(&crm, "Client"), changed(&email, "Email"));
    // Its mailbox's profile changes too.
    let mut files = email2.files.clone();
    let profile = files.get_mut("connectors/mailbox.yaml").unwrap();
    *profile = format!("{profile}\n# Newer.\n");
    email2 = pack_from_files("email", &files).unwrap();
    for (model, joins, client) in [("unseen/model", json!({ "Client": { "link": "Customer" } }), "Client"), ("crm", json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }), "Customer")] {
        let first = installed_in(model, &crm, joins);
        let over = install_with(&first.inputs.ontology, first.inputs.bindings.as_deref().unwrap(), &first.inputs.connectors, &email, &json!({}), std::slice::from_ref(&first.record)).unwrap();
        let both = sepia_ontology::Inputs { ontology: over.ontology, bindings: Some(over.bindings), connectors: over.connectors };
        let (compiled, after) = updated(&Live { inputs: both, record: first.record.clone() }, &crm, &crm2);
        assert!(compiled.ontology.object_types[client].properties.contains_key("nickname"), "{model}");
        assert_eq!(compiled.ontology.object_types["Email"].links[&snake(client)].to, client, "{model}");
        let next = update(&after.inputs, after.inputs.bindings.as_deref().unwrap(), None, &over.record, &email, &email2, &Value::Null, std::slice::from_ref(&after.record)).unwrap().installed;
        let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: next.ontology, bindings: Some(next.bindings), connectors: next.connectors.clone() }).unwrap_or_else(|o| panic!("{:#?}", o.errors));
        assert!(compiled.ontology.object_types["Email"].properties.contains_key("nickname") && compiled.ontology.object_types[client].properties.contains_key("nickname"), "{model}");
        assert!(next.connectors.iter().any(|(system, text)| system == "mailbox" && text.contains("# Newer.")), "{model}");
        assert_eq!(next.record["connectors_added"], json!(["mailbox"]));
    }
}

/// An app installed while a sort in words was still taken is read as it was meant, and can be updated.
#[test]
fn an_app_installed_with_a_sort_in_words_still_updates() {
    let with_sort = |sort: &str| pack_from_files("visits", &BTreeMap::from([("ontology.yaml".to_string(), VISITS_ONTOLOGY.to_string()), ("app.yaml".to_string(), format!("{VISITS_APP}    sort: {sort}\n"))])).unwrap();
    let (was, now) = (with_sort("due_on descending"), with_sort("{ by: name, descending: false }"));
    let mut live = installed_in("crm", &with_sort("{ by: due_on, descending: true }"), json!({}));
    let meant = live.record.clone();
    live.record["entries"][0]["sort"] = json!("due_on descending");
    live.record = installed(&json!({ "apps": [live.record] })).remove(0);
    assert_eq!(live.record, meant);
    let (_, after) = updated(&live, &was, &now);
    assert_eq!(after.record["entries"][0]["sort"], json!({ "by": "name", "descending": false }));
}

/// The guide names everything a pack may say, and its example is written the way the checker wants.
#[test]
fn the_reference_says_everything_a_pack_may_hold() {
    let known: Vec<&str> = super::manifest::pack_words().into_iter().filter(|w| !MEANING_KEYS.contains(w)).collect();
    let missing: Vec<&&str> = known.iter().filter(|w| !reference::GUIDE.contains(&format!("`{w}`")) && !reference::GUIDE.contains(&format!("`{w}:"))).collect();
    assert!(missing.is_empty(), "the guide doesn't name {missing:?}");
    let files = reference::EXAMPLE.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect();
    assert_eq!(check_pack(&pack_from_files("visits", &files).unwrap()), Vec::<String>::new());
    assert_eq!(reference::sections().len(), 16);
    for named in ["Object types", "Links", "The logic language", "Functions", "Rules", "Actions", "Security", "Bindings"] {
        assert!(reference::GUIDE.contains(&format!("`{named}`")) && reference::section(&named.to_lowercase()).is_some_and(|t| t.len() > 500), "{named}");
    }
}
