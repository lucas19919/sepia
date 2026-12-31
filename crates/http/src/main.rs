//! The `sepia-engine` program: `http` serves the engine with the app, `serve` serves MCP on stdio as the actor whose
//! token is in SEPIA_TOKEN, and the rest set Sepia up. Each finds the store through --store or SEPIA_STORE, except
//! `sdk generate`, which needs none.

use postgres::Client;
use sepia_chat::{discord, pings, slack, socket, teams};
use sepia_engine::{Engine, actors, agents, audit, first_run, live, mail, manager, production, reason, sdk, waits};
use sepia_ops::datasets;
use sepia_http::{http, mcp, wire};
use sepia_ontology::Compiled;
use serde_json::json;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How many requests are answered at once. A screen asks for up to ten things as it opens, and each waits mostly on the
/// store, so with fewer than this they'd queue behind each other.
const ANSWERING: usize = 8;

const USAGE: &str = "usage:
  sepia-engine serve MODEL_DIR [--store DSN] [--worker PATH] [--python CMD]
  sepia-engine http MODEL_DIR [--host HOST] [--port PORT] [--app DIR] [--secure-cookies] [--forwarded-for] [--agents] [--worker PATH] [--python COMMAND] [--sql-host HOST] [--sql-port PORT] [--no-sql] [--store DSN]
  sepia-engine person password MODEL_DIR ID [--store DSN]      (the password is read from stdin)
  sepia-engine ask MODEL_DIR QUESTION [--session ID] [--store DSN]
  sepia-engine agents MODEL_DIR [--once] [--store DSN]
  sepia-engine slack MODEL_DIR [--once] [--store DSN]          (posts notices to Slack, Discord and Teams, and pings, as `http` does by itself)
  sepia-engine mail MODEL_DIR [--once] [--store DSN]           (queues the day's digests, as `http` does by itself; the outbox worker sends them)
  sepia-engine mail setup MODEL_DIR --system SYSTEM --app-url URL [--digest-hour HOUR] [--store DSN]
  sepia-engine person mail MODEL_DIR ID --address ADDRESS [--digest on|off] [--store DSN]
  sepia-engine actor add MODEL_DIR ID --kind person|agent|service --level LEVEL [--compartments a,b] [--model-limit LEVEL] [--works-for PERSON] [--secret-env VARIABLE] [--store DSN]
  sepia-engine sql MODEL_DIR [--host 127.0.0.1] [--port 5433] [--store DSN]   (governed views for a BI tool, over Postgres's protocol, as `http` does by itself)
  sepia-engine agent set MODEL_DIR ID --task TEXT --handles Type.rule,Type.rule [--most-steps N] [--store DSN]
  sepia-engine ai add MODEL_DIR NAME --url URL --model MODEL --runs inside|external --highest-level LEVEL [--compartments A,B] [--key-env VARIABLE] [--dimensions N] [--closest DISTANCE] [--store DSN]
  sepia-engine ai assign MODEL_DIR JOB NAME [--store DSN]      (a job is copilot, embeddings, reranking, scans, modelling, documents, agents, or agent:ID; for embeddings, reranking and scans, NAME may be local:MODEL, and for reranking and scans, off)
  sepia-engine ai unassign MODEL_DIR JOB [--store DSN]
  sepia-engine ai list [--store DSN]
  sepia-engine ai test MODEL_DIR NAME [--embeddings|--reranking] [--store DSN]
  sepia-engine sdk generate MODEL_DIR --lang ts|py --out DIR   (a typed client for the whole model; it calls Sepia with an actor's token)
  sepia-engine eval run MODEL_DIR --as PERSON --agent AGENT --set SET [--endpoint ENDPOINT] [--store DSN]   (replays an agent on decisions people made, writing nothing)
  sepia-engine eval show MODEL_DIR --as PERSON --agent AGENT [--run RUN] [--store DSN]
  sepia-engine audit verify [--json] [--store DSN]             (walks the audit log's hash chain; exits 1 if it's broken)
  sepia-engine dataset export MODEL_DIR --out DIR [--actor ID] [--job all|copilot|agent|agent:ID] [--format sft|dpo] [--level LEVEL] [--compartments a,b] [--include-unrated] [--store DSN]";

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn store(args: &[String]) -> Result<String, Box<dyn Error>> {
    flag(args, "--store").or_else(|| std::env::var("SEPIA_STORE").ok()).ok_or_else(|| "Give the store with --store or SEPIA_STORE.".into())
}

fn model(dir: &str) -> Result<Compiled, Box<dyn Error>> {
    Ok(live::load(Path::new(dir))?)
}

fn serve(args: &[String]) -> Result<(), Box<dyn Error>> {
    let dir = args.first().ok_or(USAGE)?;
    let compiled = model(dir)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let token = std::env::var("SEPIA_TOKEN").map_err(|_| "Set SEPIA_TOKEN to this actor's token.")?;
    let actor = engine.authenticate(&token)?;
    eprintln!("sepia: serving {} at level {}", actor.id, compiled.ontology.levels[actor.clearance.level]);
    // Build's tools run the worker beside this program, as the server's manager does, unless told where it is.
    let program = flag(args, "--worker").map(PathBuf::from).or_else(|| std::env::current_exe().ok().map(|me| me.with_file_name(format!("sepia-worker{}", std::env::consts::EXE_SUFFIX))));
    let store = store(args)?;
    engine.worker = program.filter(|p| p.is_file()).map(|program| manager::Worker { program, python: flag(args, "--python"), store, model_dir: PathBuf::from(dir), drafts_dir: None });
    engine.client_name = actors::ai_token_name(&mut engine.client, &token);
    // Requests are read on a thread of their own, so the server can tell the client about changes in between.
    mcp::serve(&mut engine, &token, std::io::BufReader::new(std::io::stdin()), std::io::stdout().lock())?;
    Ok(())
}

fn add_actor(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (dir, id) = (args.first().ok_or(USAGE)?, args.get(1).ok_or(USAGE)?);
    let compiled = model(dir)?;
    let mut client = sepia_engine::connect_store(&store(args)?)?;
    sepia_schema::ensure_system_tables(&mut client)?;
    let kind = flag(args, "--kind").ok_or(USAGE)?;
    let level = flag(args, "--level").ok_or(USAGE)?;
    let compartments: Vec<String> = flag(args, "--compartments").map(|c| c.split(',').map(str::to_string).collect()).unwrap_or_default();
    let limit = flag(args, "--model-limit");
    if let Some(variable) = flag(args, "--secret-env") {
        if kind != "service" || limit.is_some() || args.iter().any(|a| a == "--works-for") {
            return Err("`--secret-env` is for a service account: give `--kind service`, without `--model-limit` or `--works-for`.".into());
        }
        let secret = std::env::var(&variable).map_err(|_| format!("Set {variable} to the account's secret where Sepia runs, then run this again."))?;
        actors::add_service(&mut client, &compiled.ontology, id, &level, &compartments, &secret)?;
        println!("{id} is set up. A SQL client signs in to `sepia-engine sql` as {id}, with the secret in {variable}.");
        return Ok(());
    }
    let token = actors::add(&mut client, &compiled.ontology, id, &kind, &level, &compartments, limit.as_deref())?;
    if let Some(person) = flag(args, "--works-for") {
        actors::set_works_for(&mut client, id, &person)?;
    }
    println!("{token}");
    Ok(())
}

fn connected(args: &[String]) -> Result<Client, Box<dyn Error>> {
    let mut client = sepia_engine::connect_store(&store(args)?)?;
    sepia_schema::ensure_system_tables(&mut client)?;
    Ok(client)
}

fn ai(args: &[String]) -> Result<(), Box<dyn Error>> {
    match args.first().map(String::as_str) {
        Some("add") => {
            let (dir, name) = (args.get(1).ok_or(USAGE)?, args.get(2).ok_or(USAGE)?);
            let compiled = model(dir)?;
            let (url, name_of_model, runs, level) = (flag(args, "--url").ok_or(USAGE)?, flag(args, "--model").ok_or(USAGE)?, flag(args, "--runs").ok_or(USAGE)?, flag(args, "--highest-level").ok_or(USAGE)?);
            let key_env = flag(args, "--key-env");
            let dimensions = flag(args, "--dimensions").map(|n| n.parse()).transpose()?;
            let closest_distance = flag(args, "--closest").map(|n| n.parse()).transpose()?;
            // The compartments it may receive, such as `--compartments hr,finance`. None unless named.
            let named: Vec<String> = flag(args, "--compartments").map(|c| c.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()).unwrap_or_default();
            let compartments = sepia_gateway::checked_compartments(&compiled.ontology.compartments, &named)?;
            let new = sepia_gateway::NewEndpoint { name, url: &url, model: &name_of_model, runs: &runs, highest_level: &level, compartments: &compartments, key_env: key_env.as_deref(), dimensions, closest_distance };
            sepia_gateway::add(&mut connected(args)?, &compiled.ontology.levels, &new)?;
            println!("{name} is set up. Give it a job with `ai assign`.");
        }
        Some("assign") => {
            model(args.get(1).ok_or(USAGE)?)?;
            let (job, name) = (args.get(2).ok_or(USAGE)?, args.get(3).ok_or(USAGE)?);
            sepia_search::local::assign(&mut connected(args)?, job, name)?;
            println!("{job} now uses {name}.");
        }
        Some("unassign") => {
            model(args.get(1).ok_or(USAGE)?)?;
            let job = args.get(2).ok_or(USAGE)?;
            sepia_search::local::unassign(&mut connected(args)?, job)?;
            println!("{job} has no endpoint now.");
        }
        Some("list") => println!("{}", sepia_gateway::list(&mut connected(args)?)?),
        Some("test") => {
            let (dir, name) = (args.get(1).ok_or(USAGE)?, args.get(2).ok_or(USAGE)?);
            let compiled = model(dir)?;
            let mut client = connected(args)?;
            let endpoint = sepia_gateway::load(&mut client, &compiled.ontology.levels, name)?.ok_or_else(|| format!("There's no endpoint called `{name}`."))?;
            if args.iter().any(|a| a == "--embeddings") {
                println!("{name} works, and its vectors are {} long.", sepia_gateway::test_embed(&mut client, &endpoint)?);
            } else if args.iter().any(|a| a == "--reranking") {
                sepia_gateway::test_rerank(&mut client, &endpoint)?;
                println!("{name} works.");
            } else {
                sepia_gateway::test_chat(&mut client, &endpoint)?;
                println!("{name} works.");
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn set_agent(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (dir, id) = (args.first().ok_or(USAGE)?, args.get(1).ok_or(USAGE)?);
    model(dir)?;
    let task = flag(args, "--task").ok_or(USAGE)?;
    let handles: Vec<String> = flag(args, "--handles").ok_or(USAGE)?.split(',').map(str::to_string).collect();
    let most_steps = flag(args, "--most-steps").map(|n| n.parse()).transpose()?;
    agents::set(&mut connected(args)?, id, &task, &handles, most_steps)?;
    println!("{id} is set up. Give it a model with `ai assign MODEL_DIR agent:{id} NAME`.");
    Ok(())
}

fn ask(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (dir, question) = (args.first().ok_or(USAGE)?, args.get(1).ok_or(USAGE)?);
    let compiled = model(dir)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let token = std::env::var("SEPIA_TOKEN").map_err(|_| "Set SEPIA_TOKEN to your token.")?;
    let actor = engine.authenticate(&token)?;
    let follows = flag(args, "--session").map(|n| n.parse()).transpose()?;
    println!("{}", reason::ask(&mut engine, &actor, question, follows));
    Ok(())
}

fn run_agents(args: &[String]) -> Result<(), Box<dyn Error>> {
    let compiled = model(args.first().ok_or(USAGE)?)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let once = args.iter().any(|a| a == "--once");
    loop {
        // Runs whose undo window is over go ahead first, so `--once` leaves none waiting past its time.
        waits::go_ahead_due(&mut engine);
        let report = agents::run_once(&mut engine);
        if once {
            println!("{report}");
            return Ok(());
        }
        // Only how many, because what an agent says can quote a stored value, and this goes to the server's log.
        if let Some(handled) = report["handled"].as_array().filter(|handled| !handled.is_empty()) {
            eprintln!("sepia: agents handled {} flags", handled.len());
        }
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
}

fn run_slack(args: &[String]) -> Result<(), Box<dyn Error>> {
    let compiled = model(args.first().ok_or(USAGE)?)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let once = args.iter().any(|a| a == "--once");
    loop {
        let report = serde_json::json!({ "slack": slack::run_once(&mut engine), "discord": discord::run_once(&mut engine), "teams": teams::run_once(&mut engine), "pings": pings::run_once(&mut engine) });
        if once {
            println!("{report}");
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
}

fn run_mail(args: &[String]) -> Result<(), Box<dyn Error>> {
    let compiled = model(args.first().ok_or(USAGE)?)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let once = args.iter().any(|a| a == "--once");
    loop {
        let report = mail::run_once(&mut engine);
        if once {
            println!("{report}");
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// What a change from the command line said, or why it was refused.
fn said(result: Result<serde_json::Value, String>) -> Result<(), Box<dyn Error>> {
    match result {
        Ok(value) => {
            println!("{value}");
            Ok(())
        }
        Err(why) => Err(why.into()),
    }
}

fn setup_mail(args: &[String]) -> Result<(), Box<dyn Error>> {
    let compiled = model(args.first().ok_or(USAGE)?)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let mut given = serde_json::json!({ "system": flag(args, "--system").ok_or(USAGE)?, "app_url": flag(args, "--app-url").ok_or(USAGE)? });
    if let Some(hour) = flag(args, "--digest-hour") {
        given["digest_hour"] = serde_json::json!(hour.parse::<i64>().map_err(|_| "--digest-hour is an hour of the day in UTC, from 0 to 23.")?);
    }
    said(mail::set_config(&mut engine, &given))
}

fn person_mail(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (dir, id) = (args.first().ok_or(USAGE)?, args.get(1).ok_or(USAGE)?);
    let compiled = model(dir)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let digest = match flag(args, "--digest").as_deref() {
        None | Some("off") => false,
        Some("on") => true,
        Some(_) => return Err("--digest is on or off.".into()),
    };
    said(mail::set_person(&mut engine, id, &serde_json::json!({ "address": flag(args, "--address").ok_or(USAGE)?, "digest": digest }), "operator"))
}

fn serve_http(args: &[String]) -> Result<(), Box<dyn Error>> {
    let model_dir = PathBuf::from(args.first().ok_or(USAGE)?);
    // With SEPIA_PROD=1, a setting only safe on a developer's machine stops it here, before it touches anything.
    production::check(args.iter().any(|a| a == "--forwarded-for"))?;
    let store = store(args)?;
    // A new install starts with an empty workspace, and its first model is drafted from a source in Build's Connect.
    if live::start_empty(&model_dir)? {
        eprintln!("sepia: started an empty workspace in {}. Once the first admin is made, connect a source in Build to draft its first model.", model_dir.display());
    }
    let live = live::Live::new(Some(model_dir.clone()), live::load(&model_dir)?);
    let host = flag(args, "--host").unwrap_or_else(|| "127.0.0.1".to_string());
    let port = flag(args, "--port").unwrap_or_else(|| "8787".to_string());
    // The store is brought up to date once, here, and a connection set up the way every thread sets up its own, before
    // anything answers a request. So no request waits on a migration, and a store the threads couldn't use stops the
    // server here instead of leaving it listening with nothing able to answer.
    let compiled = live.current();
    let mut engine = Engine::open(&compiled, &store)?;
    // A new install has nobody who may manage it, so its first admin is made in the browser with a code that only
    // this log shows.
    if let Some(code) = first_run::new_code(&mut engine)? {
        eprintln!("{}", first_run::announcement(&code, production::public_url().as_deref()));
    }
    // The services Sepia runs beside itself read their keys from the folders it writes them to, before they start.
    sepia_ops::register();
    for said in sepia_ops::managed::write_key_files(&mut engine.client) {
        eprintln!("sepia: {said}");
    }
    drop(engine);
    drop(compiled);
    let dir = flag(args, "--app").map(PathBuf::from).or_else(|| Some(PathBuf::from("app/dist")).filter(|d| d.join("index.html").is_file()));
    // The manager runs the worker that sits beside this program, unless told where it is.
    let program = flag(args, "--worker").map(PathBuf::from).or_else(|| std::env::current_exe().ok().map(|me| me.with_file_name(format!("sepia-worker{}", std::env::consts::EXE_SUFFIX))));
    let worker = program.filter(|p| p.is_file()).map(|program| manager::Worker { program, python: flag(args, "--python"), store: store.clone(), model_dir: model_dir.clone(), drafts_dir: None });
    if worker.is_none() {
        eprintln!("sepia: there's no sepia-worker beside this, so the manager can't run syncs or onboarding");
    }
    // --secure-cookies is for serving over HTTPS, through something in front that adds TLS: cookies are then only sent
    // over HTTPS, and browsers are told to keep to it. --forwarded-for is for when that proxy adds X-Forwarded-For.
    let app = http::App { dir, secure_cookie: args.iter().any(|a| a == "--secure-cookies"), worker, forwarded_for: args.iter().any(|a| a == "--forwarded-for") };
    // It's only plain HTTP, so anywhere other than this machine needs something in front of it that adds TLS.
    let server = http::HttpServer::bind(&format!("{host}:{port}"))?;
    // In a container the address it listens on isn't the one a browser opens, so the log gives both when it knows it.
    match production::public_url() {
        Some(url) => eprintln!("sepia: listening on http://{host}:{port}, which people open at {url}"),
        None => eprintln!("sepia: listening on http://{host}:{port}"),
    }
    // With --agents, the internal agents run here too, so one command runs everything.
    let with_agents = args.iter().any(|a| a == "--agents");
    let scheduled = app.worker.clone();
    // Governed views for BI tools over Postgres's protocol, unless told not to, with a copy of the model of its own.
    // A port that's taken, or a setting that would send secrets in the clear, leaves it off and says why, and the rest
    // runs.
    let sql = if args.iter().any(|a| a == "--no-sql") {
        None
    } else {
        match sql_listener(args).and_then(|(listener, options, port)| Ok((listener, options, port, live::load(&model_dir)?))) {
            Ok((listener, options, port, compiled)) => {
                wire::announce(port, options.tls.is_some());
                Some((listener, options, Arc::new(live::Live::new(Some(model_dir.clone()), compiled))))
            }
            Err(e) => {
                eprintln!("sepia: the SQL server for BI tools is off: {e}");
                None
            }
        }
    };
    // Sleeps in short steps so SIGTERM wakes every background loop promptly without `std::process::exit(0)`.
    let sleep_unless_stopping = |secs: u64| -> bool {
        for _ in 0..secs {
            if production::STOPPING.load(std::sync::atomic::Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        !production::STOPPING.load(std::sync::atomic::Ordering::SeqCst)
    };
    std::thread::scope(|scope| {
        // Syncs on a schedule, if one is set in the pipeline. It looks every minute, and a sync that's due starts the
        // same way one from the pipeline does, so two never run at once.
        if let Some(worker) = scheduled {
            let (live, store) = (&live, &store);
            scope.spawn(move || while sleep_unless_stopping(60) {
                let compiled = live.current();
                match Engine::connect(&compiled, store) {
                    Ok(mut engine) => {
                        if let Some(started) = manager::run_schedule(&mut engine, &worker) {
                            eprintln!("sepia: a scheduled sync {}", if started["started"] == true { "started" } else { "was due, but another is running" });
                        }
                        // Backups: the nightly one, and on its day the restore check, once each is due.
                        if let Some(said) = sepia_ops::backups::run_due(&mut engine.client, store) {
                            eprintln!("sepia: {said}");
                        }
                        // Then a fix is drafted for each problem with the data that a change to the model can fix.
                        for step in manager::draft_fixes(&mut engine, &worker) {
                            if step.get("error").is_some() {
                                eprintln!("sepia: a fix for a problem with the data couldn't be started: {}", step["message"].as_str().unwrap_or("it didn't say why"));
                            }
                        }
                    }
                    Err(e) => eprintln!("sepia: couldn't open the store to look for a scheduled sync, so it tries again in a minute: {e}"),
                }
            });
        }
        // A new code for the first admin when the last one ends, until someone may manage Sepia.
        scope.spawn(|| while sleep_unless_stopping(60) {
            let compiled = live.current();
            let Ok(mut engine) = Engine::connect(&compiled, &store) else { continue };
            if first_run::open(&mut engine).is_ok_and(|open| !open) {
                break;
            }
            match first_run::renew(&mut engine) {
                Ok(Some(code)) => eprintln!("{}", first_run::announcement(&code, production::public_url().as_deref())),
                Ok(None) => {}
                Err(e) => eprintln!("sepia: couldn't look at the first admin's code, so it looks again in a minute: {e}"),
            }
        });
        // Slack's, Discord's and Teams' notices, which do nothing until each is set up in settings, then pings: agents'
        // questions, and the notices each person chose, by their channel or by email.
        scope.spawn(|| while sleep_unless_stopping(20) {
            let compiled = live.current();
            match Engine::connect(&compiled, &store) {
                Ok(mut engine) => {
                    live.catch_up(&mut engine.client);
                    if Arc::ptr_eq(&compiled, &live.current()) {
                        slack::run_once(&mut engine);
                        discord::run_once(&mut engine);
                        teams::run_once(&mut engine);
                        pings::run_once(&mut engine);
                    }
                }
                Err(e) => eprintln!("sepia: couldn't open the store for Slack's and Teams' notices, so they try again in 20 seconds: {e}"),
            }
        });
        // Governed views for BI tools over Postgres's protocol.
        if let Some((listener, options, sql_live)) = sql {
            let store = store.clone();
            std::thread::spawn(move || {
                if let Err(e) = wire::serve_with(listener, sql_live, store, options) {
                    eprintln!("sepia: the SQL server for BI tools stopped: {e}");
                }
            });
        }
        scope.spawn(|| socket::run_slack_until(&live, &store, &production::STOPPING));
        scope.spawn(|| socket::run_discord_until(&live, &store, &production::STOPPING));
        // The day's digests, which do nothing until mail is set up in settings. The outbox worker sends them.
        scope.spawn(|| while sleep_unless_stopping(60) {
            let compiled = live.current();
            match Engine::connect(&compiled, &store) {
                Ok(mut engine) => {
                    live.catch_up(&mut engine.client);
                    if Arc::ptr_eq(&compiled, &live.current()) {
                        mail::run_once(&mut engine);
                        sepia_ops::managed::mail::run_once(&mut engine);
                    }
                }
                Err(e) => eprintln!("sepia: couldn't open the store for the day's digests, so they try again in a minute: {e}"),
            }
        });
        // Runs whose undo window is over go ahead, as whoever proposed them.
        scope.spawn(|| while sleep_unless_stopping(waits::EVERY_SECONDS) {
            let compiled = live.current();
            match Engine::connect(&compiled, &store) {
                Ok(mut engine) => {
                    live.catch_up(&mut engine.client);
                    if Arc::ptr_eq(&compiled, &live.current()) {
                        waits::go_ahead_due(&mut engine);
                    }
                }
                Err(e) => eprintln!("sepia: couldn't open the store to take waiting runs ahead, so it tries again in a few seconds: {e}"),
            }
        });
        if with_agents {
            scope.spawn(|| {
                let mut last = None::<std::time::Instant>;
                while !production::STOPPING.load(std::sync::atomic::Ordering::SeqCst) {
                    let compiled = live.current();
                    match Engine::connect(&compiled, &store) {
                        Ok(mut engine) => {
                            live.catch_up(&mut engine.client);
                            // A new model since this round began means opening again with it.
                            if !Arc::ptr_eq(&compiled, &live.current()) {
                                continue;
                            }
                            // A round every 30 seconds, and sooner when someone mentioned an agent in a record's notes,
                            // since they're waiting for its answer.
                            if last.is_none_or(|at: std::time::Instant| at.elapsed().as_secs() >= 30) || agents::mentioned_waiting(&mut engine) {
                                last = Some(std::time::Instant::now());
                                let report = agents::run_once(&mut engine);
                                if let Some(handled) = report["handled"].as_array().filter(|handled| !handled.is_empty()) {
                                    eprintln!("sepia: agents handled {} flags", handled.len());
                                }
                            }
                        }
                        Err(e) => eprintln!("sepia: the agents couldn't open the store, so they try again in 30 seconds: {e}"),
                    }
                    if !sleep_unless_stopping(5) {
                        break;
                    }
                }
            });
        }
        // A SIGTERM, as `docker stop` sends, lets in-flight requests finish and wakes every scoped background loop.
        production::stop_on_sigterm();
        http::serve_until(&server, &live, &store, ANSWERING, &app, &production::STOPPING);
        eprintln!("sepia: told to stop, so the requests it was answering are finished and it has stopped");
    });
    Ok(())
}

/// The SQL server's listener and how it takes connections, from `--sql-host` and `--sql-port` (or `SEPIA_SQL_HOST` and
/// `SEPIA_SQL_PORT`), 127.0.0.1 and 5433 by default, with TLS when `SEPIA_SQL_TLS_CERT` and `SEPIA_SQL_TLS_KEY` name its
/// certificate and key. Without TLS it only listens on this machine, so a secret never crosses a network in the clear.
fn sql_listener(args: &[String]) -> Result<(std::net::TcpListener, wire::Options, u16), Box<dyn Error>> {
    let host = flag(args, "--sql-host").or_else(|| std::env::var("SEPIA_SQL_HOST").ok()).unwrap_or_else(|| "127.0.0.1".to_string());
    let port = flag(args, "--sql-port").or_else(|| std::env::var("SEPIA_SQL_PORT").ok()).unwrap_or_else(|| "5433".to_string());
    let port: u16 = port.parse().map_err(|_| format!("`{port}` isn't a port. Give the SQL server's port as a number, such as 5433."))?;
    let tls = match (std::env::var("SEPIA_SQL_TLS_CERT").ok().filter(|v| !v.is_empty()), std::env::var("SEPIA_SQL_TLS_KEY").ok().filter(|v| !v.is_empty())) {
        (Some(cert), Some(key)) => Some(wire::Tls { cert: PathBuf::from(cert), key: PathBuf::from(key) }),
        (None, None) => None,
        _ => return Err("only one of SEPIA_SQL_TLS_CERT and SEPIA_SQL_TLS_KEY is set. Set both, to the certificate's and the key's PEM files, or neither.".into()),
    };
    let loopback = host.parse::<std::net::IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(host == "localhost");
    if !loopback && tls.is_none() {
        return Err(format!("it would listen on {host} without TLS, so secrets would cross the network in the clear. Set SEPIA_SQL_TLS_CERT and SEPIA_SQL_TLS_KEY, or listen on 127.0.0.1.").into());
    }
    let listener = std::net::TcpListener::bind(format!("{host}:{port}")).map_err(|e| format!("it couldn't listen on {host}:{port} ({e}). Give another port with --sql-port or SEPIA_SQL_PORT."))?;
    let plain = if tls.is_some() { wire::Plain::Loopback } else { wire::Plain::Anyone };
    eprintln!("sepia: governed views on postgres://{host}:{port}, for BI tools{}", if tls.is_some() { ", over TLS from other machines" } else { ", on this machine only" });
    Ok((listener, wire::Options { tls, plain }, port))
}

fn serve_sql(args: &[String]) -> Result<(), Box<dyn Error>> {
    let model_dir = PathBuf::from(args.first().ok_or(USAGE)?);
    let live = Arc::new(live::Live::new(Some(model_dir.clone()), live::load(&model_dir)?));
    let store = store(args)?;
    let compiled = live.current();
    drop(Engine::open(&compiled, &store)?);
    drop(compiled);
    // `--host` and `--port` here, as before; the rest as `http`'s.
    let mut named: Vec<String> = args.to_vec();
    for (from, to) in [("--host", "--sql-host"), ("--port", "--sql-port")] {
        if let Some(i) = named.iter().position(|a| a == from) {
            named[i] = to.to_string();
        }
    }
    let (listener, options, _) = sql_listener(&named)?;
    wire::serve_with(listener, live, store, options)
}

fn set_password(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (dir, id) = (args.first().ok_or(USAGE)?, args.get(1).ok_or(USAGE)?);
    model(dir)?;
    let mut client = sepia_engine::connect_store(&store(args)?)?;
    sepia_schema::ensure_system_tables(&mut client)?;
    // It comes on stdin, so it's in no command line or shell history.
    let mut password = String::new();
    std::io::stdin().read_line(&mut password)?;
    actors::set_password(&mut client, id, password.trim_end_matches(['\r', '\n']))?;
    eprintln!("The password for {id} is set.");
    Ok(())
}

fn export_dataset(args: &[String]) -> Result<(), Box<dyn Error>> {
    let dir = args.first().ok_or(USAGE)?;
    let out_dir = flag(args, "--out").ok_or("Give an output directory with --out DIR.")?;
    let compiled = model(dir)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let actor = match flag(args, "--actor") {
        Some(id) => actors::current(&mut engine.client, &compiled.ontology, &id)?,
        None => {
            let token = std::env::var("SEPIA_TOKEN").map_err(|_| "Give --actor ID or set SEPIA_TOKEN.")?;
            engine.authenticate(&token)?
        }
    };
    let mut body = serde_json::json!({
        "job": flag(args, "--job").unwrap_or_else(|| "all".to_string()),
        "format": flag(args, "--format").unwrap_or_else(|| "sft".to_string()),
        "include_unrated": args.iter().any(|a| a == "--include-unrated"),
    });
    if let Some(level) = flag(args, "--level") {
        body["level"] = serde_json::json!(level);
    }
    if let Some(comps) = flag(args, "--compartments") {
        let list: Vec<String> = comps.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
        body["compartments"] = serde_json::json!(list);
    }
    if let Some(since) = flag(args, "--since") {
        body["since"] = serde_json::json!(since);
    }
    if let Some(limit) = flag(args, "--limit").and_then(|n| n.parse::<u64>().ok()) {
        body["limit"] = serde_json::json!(limit);
    }
    let exported = datasets::export(&mut engine, &actor, &body);
    let (data_path, manifest_path) = datasets::write_bundle(Path::new(&out_dir), &exported)?;
    println!(
        "{}",
        serde_json::json!({
            "ok": true,
            "data": data_path,
            "manifest_file": manifest_path,
            "manifest": exported["manifest"],
        })
    );
    Ok(())
}

/// Writes the typed client for a model folder. It names the whole model, since whoever has the folder has the model,
/// and it reads nothing: every call it makes is checked by the guard as the actor whose token it's given.
fn generate_sdk(args: &[String]) -> Result<(), Box<dyn Error>> {
    let dir = args.first().ok_or(USAGE)?;
    let lang = flag(args, "--lang").ok_or("Say which language with --lang ts or --lang py.")?;
    let lang = sdk::Lang::parse(&lang).ok_or_else(|| format!("There's no client in `{lang}`. Give --lang ts or --lang py."))?;
    let out = flag(args, "--out").ok_or("Give a folder to write the client to with --out DIR.")?;
    let compiled = model(dir)?;
    let source = sdk::generate(&sdk::whole_model(&compiled), lang);
    let path = sdk::write(Path::new(&out), lang, &source).map_err(|e| format!("The client couldn't be written to {out}: {e}. Check the folder can be written to."))?;
    println!("Wrote {}, for model version {}.", path.display(), compiled.version);
    Ok(())
}

/// `eval run` replays an agent on one of its eval sets, in a dry run that writes nothing and puts nothing in the
/// outbox, and `eval show` prints its Evaluations. Both are calls by the person named with `--as`, who has to be one.
fn eval(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (command, dir) = (args.first().ok_or(USAGE)?, args.get(1).ok_or(USAGE)?);
    let mut asked = json!({ "agent": flag(args, "--agent").ok_or(USAGE)? });
    let number = |name: &str| flag(args, name).map(|n| n.parse::<i64>().map_err(|_| format!("`{name}` is a number. Give the one `eval show` prints."))).transpose();
    let tool = match command.as_str() {
        "run" => {
            asked["set"] = json!(number("--set")?.ok_or(USAGE)?);
            if let Some(endpoint) = flag(args, "--endpoint") {
                asked["endpoint"] = json!(endpoint);
            }
            "run_agent_eval"
        }
        "show" => {
            if let Some(run) = number("--run")? {
                asked["run"] = json!(run);
            }
            "agent_evals"
        }
        _ => return Err(USAGE.into()),
    };
    let compiled = model(dir)?;
    let mut engine = Engine::open(&compiled, &store(args)?)?;
    let person = flag(args, "--as").ok_or(USAGE)?;
    let actor = actors::current(&mut engine.client, &compiled.ontology, &person).map_err(|_| format!("There's no account called `{person}` that can be used. Give the id of a person in Settings → People."))?;
    if actor.kind != "person" {
        return Err("An agent is evaluated by a person. Give the id of the person it works for, or of someone who may manage.".into());
    }
    let answer = engine.call(&actor, tool, &asked);
    if answer.get("error").is_some() {
        let said = |key: &str| answer[key].as_str().unwrap_or_default().to_string();
        return Err(format!("{} {}", said("message"), said("fix")).trim().into());
    }
    println!("{answer}");
    Ok(())
}

/// Walks the audit log's chain and says whether it holds, and if not, the first entry changed or where entries are
/// missing. It only reads: it doesn't migrate the store, so an auditor can run it against a copy as it is.
fn verify_audit(args: &[String]) -> Result<(), Box<dyn Error>> {
    let mut client = sepia_engine::connect_store(&store(args)?)?;
    // Seal any newly committed entries if writable; read-only auditor connections skip sealing and still verify.
    let _ = audit::seal_pending(&mut client);
    let found = audit::verify(&mut client).map_err(|e| {
        format!("The audit log couldn't be checked: {e}. Check the store is reachable, and that this version of Sepia has started on it once, which starts the chain.")
    })?;
    if args.iter().any(|a| a == "--json") {
        println!("{}", found.report());
    } else if found.holds() {
        match (found.first, found.last) {
            (Some(first), Some(last)) => println!("The audit log's chain holds: {} entries chained, #{first} to #{last}.", found.chained),
            _ => println!("The audit log has no chained entries yet: the chain starts with the first entry Sepia writes."),
        }
        if found.before_chain > 0 {
            println!("{} entries were written before the chain began, so they can't be checked.", found.before_chain);
        }
    } else {
        println!("The audit log's chain is broken. {}", found.breaks[0].line());
        if found.breaks.len() > 1 {
            let more = if found.breaks.len() == audit::MOST_BREAKS { format!("the first {}", audit::MOST_BREAKS) } else { "all of them".to_string() };
            println!("Every break found, {more}:");
            for b in &found.breaks {
                println!("  {}", b.line());
            }
        }
    }
    if !found.holds() {
        std::process::exit(1);
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("http") => serve_http(&args[1..]),
        Some("sql") => serve_sql(&args[1..]),
        Some("ask") => ask(&args[1..]),
        Some("agents") => run_agents(&args[1..]),
        Some("slack") => run_slack(&args[1..]),
        Some("mail") if args.get(1).map(String::as_str) == Some("setup") => setup_mail(&args[2..]),
        Some("mail") => run_mail(&args[1..]),
        Some("person") if args.get(1).map(String::as_str) == Some("mail") => person_mail(&args[2..]),
        Some("ai") => ai(&args[1..]),
        Some("audit") if args.get(1).map(String::as_str) == Some("verify") => verify_audit(&args[2..]),
        Some("eval") => eval(&args[1..]),
        Some("dataset") if args.get(1).map(String::as_str) == Some("export") => export_dataset(&args[2..]),
        Some("sdk") if args.get(1).map(String::as_str) == Some("generate") => generate_sdk(&args[2..]),
        Some("agent") if args.get(1).map(String::as_str) == Some("set") => set_agent(&args[2..]),
        Some("actor") if args.get(1).map(String::as_str) == Some("add") => add_actor(&args[2..]),
        Some("person") if args.get(1).map(String::as_str) == Some("password") => set_password(&args[2..]),
        _ => Err(USAGE.into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
