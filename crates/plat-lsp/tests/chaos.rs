//! A language server that misbehaves in every way real ones do.
//!
//! Whatever it does, each lookup must end in the right answer or in an
//! explicit failure. A wire must never disappear without a trace.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plat_lsp::{
    Answer, Batch, Change, Client, Event, Failure, Limits, Location, Place, Readiness, RelPath,
    Settings, StartError, Workspace,
};
use plat_model::{H128, LineCol};
use serde_json::{Value, json};
use tokio::io::{
    AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, duplex, split,
};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};

const WINDOW: usize = 64;

/// How the fake server behaves.
///
/// Its documents have one word per line. A number `n` is a reference to line
/// `n` of `target.rs`. Other words trigger particular behaviour.
#[derive(Clone, Default)]
struct Script {
    seed: u64,
    /// How many lookups in 100 to refuse with an error that passes.
    refuse: u32,
    /// Drop the connection after this many replies.
    die_after: Option<usize>,
    /// Needs this long to load. Until then, every answer is "no definition".
    loading: Option<Duration>,
    /// Loads everything again once this many lookups have come in.
    reload_after: Option<usize>,
    /// Says that it is loaded the way the C# server does: with a notification of its own, and
    /// with problems only in the log.
    terse: bool,
}

/// What the fake server noticed.
#[derive(Default, Debug)]
struct Seen {
    most_in_flight: usize,
    refused: usize,
    cancelled: usize,
    questions_answered: usize,
    /// What it was told about documents.
    told: Vec<String>,
    broken_rules: Vec<String>,
}

async fn read_messages(input: ReadHalf<DuplexStream>, messages: mpsc::UnboundedSender<Value>) {
    let mut input = BufReader::new(input);
    let mut line = String::new();
    while input.read_line(&mut line).await.is_ok_and(|count| count > 0) {
        let length: usize = line.trim().strip_prefix("Content-Length: ").unwrap().parse().unwrap();
        let mut body = vec![0; length + 2];
        input.read_exact(&mut body).await.unwrap();
        let _ = messages.send(serde_json::from_slice(&body[2..]).unwrap());
        line.clear();
    }
}

async fn fake_server(stream: DuplexStream, script: Script) -> Seen {
    let (input, mut output) = split(stream);
    let (sender, mut messages) = mpsc::unbounded_channel();
    let reader = tokio::spawn(read_messages(input, sender));
    let mut rng = fastrand::Rng::with_seed(script.seed);
    let mut seen = Seen::default();
    let mut documents: HashMap<String, String> = HashMap::new();
    let mut running: Vec<(Instant, Value)> = Vec::new();
    let mut loaded_at = script.loading.map(|time| Instant::now() + time);
    let mut replies = 0;
    let mut lookups = 0;
    let mut is_set_up = false;
    let status = |quiescent: bool| {
        let params =
            json!({ "health": "warning", "quiescent": quiescent, "message": "missing dependency" });
        json!({ "method": "experimental/serverStatus", "params": params })
    };

    loop {
        let due = running.iter().map(|(due, _)| *due).chain(loaded_at).min();
        let mut outbox = Vec::new();
        tokio::select! {
            message = messages.recv() => {
                let Some(message) = message else { break };
                let uri = message["params"]["textDocument"]["uri"].as_str().unwrap_or_default().to_owned();
                match message["method"].as_str() {
                    Some("initialize") => {
                        let folders = message["params"]["workspaceFolders"].as_array().unwrap();
                        assert_eq!(folders[1]["name"], "tools");
                        let capabilities = json!({ "capabilities": { "definitionProvider": true } });
                        outbox.push(json!({ "id": message["id"], "result": capabilities }));
                    }
                    Some("fake/setup") => {
                        assert_eq!(message["params"], json!({ "plugin": "a" }));
                        is_set_up = true;
                        outbox.push(json!({ "id": message["id"], "result": null }));
                    }
                    Some("textDocument/didOpen" | "textDocument/didChange" | "textDocument/didClose") => {
                        if !is_set_up {
                            seen.broken_rules.push("documents before the setup".into());
                        }
                        if !running.is_empty() {
                            seen.broken_rules.push(format!("{} during {} queries", message["method"], running.len()));
                        }
                        let method = message["method"].as_str().unwrap();
                        seen.told.push(method.trim_start_matches("textDocument/did").to_owned());
                        let params = &message["params"];
                        let changed = params["contentChanges"][0]["text"].as_str();
                        // Like rust-analyzer, it goes on with the last text for a while after closing.
                        if let Some(text) = changed.or(params["textDocument"]["text"].as_str()) {
                            documents.insert(uri, text.to_owned());
                        }
                    }
                    Some("textDocument/definition") => {
                        lookups += 1;
                        if script.reload_after == Some(lookups) {
                            loaded_at = script.loading.map(|time| Instant::now() + time);
                            outbox.push(status(false));
                        }
                        let id = &message["id"];
                        let line = message["params"]["position"]["line"].as_u64().unwrap() as usize;
                        let word = documents.get(&uri).and_then(|text| text.lines().nth(line));
                        let error = |code| json!({ "id": id, "error": { "code": code, "message": "no" } });
                        seen.most_in_flight = seen.most_in_flight.max(running.len() + 1);
                        let reply = if word == Some("busy") || rng.u32(..100) < script.refuse {
                            seen.refused += 1;
                            error(-32801 - (line % 3) as i64)
                        } else {
                            match word {
                                Some("hang") => continue,
                                _ if loaded_at.is_some() => json!({ "id": id, "result": null }),
                                None => error(-32602),
                                Some("broken") => error(-32603),
                                Some("nothing") => json!({ "id": id, "result": null }),
                                Some("empty") => json!({ "id": id, "result": [] }),
                                Some(number) => {
                                    let start = json!({ "line": number.parse::<u32>().unwrap(), "character": 4 });
                                    let target = uri.rsplit_once('/').unwrap().0.to_owned() + "/target.rs";
                                    let end = json!({ "line": start["line"], "character": 9 });
                                    let range = json!({ "start": start, "end": end });
                                    // Servers use all three shapes, whatever the client says it supports.
                                    let result = match line % 3 {
                                        0 => json!({ "uri": target, "range": range }),
                                        1 => json!([{ "uri": target, "range": range }]),
                                        _ => json!([{
                                            "targetUri": target,
                                            "targetRange": range,
                                            "targetSelectionRange": range,
                                        }]),
                                    };
                                    json!({ "id": id, "result": result })
                                }
                            }
                        };
                        running.push((Instant::now() + Duration::from_micros(rng.u64(..2000)), reply));
                    }
                    Some("workspace/didChangeWatchedFiles") => {
                        if !running.is_empty() {
                            seen.broken_rules.push("files on the disk changed during queries".into());
                        }
                        for change in message["params"]["changes"].as_array().unwrap() {
                            let (_, file) = change["uri"].as_str().unwrap().rsplit_once('/').unwrap();
                            seen.told.push(format!("{file} {}", change["type"]));
                        }
                    }
                    Some("$/cancelRequest") => seen.cancelled += 1,
                    Some(_) => {}
                    None if message["id"] == "question" => {
                        assert_eq!(message["result"], json!([{ "option": 1 }, null]));
                        seen.questions_answered += 1;
                    }
                    None => seen.broken_rules.push(format!("unexpected reply {message}")),
                }
            }
            () = async { sleep_until(due.unwrap()).await }, if due.is_some() => {
                if loaded_at.is_some_and(|at| at <= Instant::now()) {
                    loaded_at = None;
                    if script.terse {
                        let log = "[init] [loader] a.csproj has unresolved dependencies";
                        let params = json!({ "type": 2, "message": log });
                        outbox.push(json!({ "method": "window/logMessage", "params": params }));
                        outbox.push(json!({ "method": "fake/loaded" }));
                    } else {
                        outbox.push(status(true));
                    }
                }
                let now = Instant::now();
                outbox.extend(running.extract_if(.., |(due, _)| *due <= now).map(|(_, reply)| reply));
                if rng.u32(..20) == 0 {
                    let items = json!({ "items": [{ "section": "fake" }, { "section": "other" }] });
                    outbox.push(json!({ "id": "question", "method": "workspace/configuration", "params": items }));
                    outbox.push(json!({ "method": "window/logMessage", "params": { "type": 3, "message": "hi" } }));
                }
            }
        }
        for mut message in outbox {
            message["jsonrpc"] = json!("2.0");
            let body = message.to_string();
            let framed = format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
            // Messages arrive in pieces of any size.
            let mut rest = &framed[..];
            while !rest.is_empty() {
                let (now, later) = rest.split_at(rng.usize(1..=rest.len()));
                if output.write_all(now).await.is_err() {
                    return seen;
                }
                rest = later;
            }
            replies += 1;
            if script.die_after.is_some_and(|limit| replies >= limit) {
                reader.abort();
                return seen;
            }
        }
    }
    seen
}

/// The report of a server that should be finishing.
async fn finish(server: JoinHandle<Seen>) -> Seen {
    timeout(Duration::from_secs(10), server)
        .await
        .expect("the server was not told to exit")
        .unwrap()
}

async fn connect(script: Script, limits: Limits) -> (Client, JoinHandle<Seen>) {
    let (ours, theirs) = duplex(1 << 12);
    let readiness = match script.loading {
        None => Readiness::Immediate,
        Some(_) if script.terse => {
            Readiness::WhenNotified { method: "fake/loaded", problems: &["has unresolved"] }
        }
        Some(_) => Readiness::WhenQuiescent,
    };
    let server = tokio::spawn(fake_server(theirs, script));
    let workspace = Workspace::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let configuration = json!({ "fake": { "option": 1 } });
    let settings = Settings {
        options: Value::Null,
        configuration,
        setup: vec![("fake/setup", json!({ "plugin": "a" }))],
        folders: vec!["/some/where/tools".into()],
        readiness,
    };
    let (input, output) = split(ours);
    (Client::connect(input, output, workspace, settings, limits).await.unwrap(), server)
}

fn document(rng: &mut fastrand::Rng) -> String {
    let word = |_| match rng.u32(..10) {
        0 => "nothing".to_owned(),
        1 => "empty".to_owned(),
        2 => "broken".to_owned(),
        _ => rng.u32(..1000).to_string(),
    };
    (0..80).map(word).collect::<Vec<_>>().join("\n")
}

fn batch(file: &RelPath, text: &str) -> Batch {
    let positions =
        (0..text.lines().count()).map(|line| LineCol { line: line as u32, col: 0 }).collect();
    Batch { file: file.clone(), content: H128::of_source(text.as_bytes()), positions }
}

fn text(file: &RelPath, text: &str) -> Change {
    Change::Text { file: file.clone(), language: "fake", text: text.to_owned() }
}

fn truth(word: &str) -> Answer {
    match word {
        "nothing" | "empty" => Answer::NotFound,
        "broken" => Answer::Failed(Failure::Refused { code: -32603, message: "no".into() }),
        number => Answer::Found(vec![Location {
            place: Place::Inside(RelPath::new("target.rs")),
            start: LineCol { line: number.parse().unwrap(), col: 4 },
            end: LineCol { line: number.parse().unwrap(), col: 9 },
        }]),
    }
}

/// Files change while they are being resolved, and every sixth lookup is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hostile_server_loses_nothing() {
    let mut total = Seen::default();
    let mut stale = 0;
    for seed in 0..5 {
        let (client, server) =
            connect(Script { seed, refuse: 16, ..Script::default() }, Limits::default()).await;
        let mut rng = fastrand::Rng::with_seed(seed);
        let files: Vec<_> = (0..20).map(|i| RelPath::new(format!("file{i}.rs"))).collect();
        let texts: HashMap<_, _> =
            files.iter().map(|file| (file.clone(), document(&mut rng))).collect();
        client.sync(texts.iter().map(|(file, content)| text(file, content))).await;
        let texts = Arc::new(Mutex::new(texts));

        let resolvers = files.iter().cloned().map(|file| {
            let (client, texts) = (client.clone(), texts.clone());
            tokio::spawn(async move {
                let current = || texts.lock().unwrap()[&file].clone();
                let mut stale = 0;
                loop {
                    let text = current();
                    match client.definitions(&batch(&file, &text)).await {
                        Ok(answers) => {
                            let expected: Vec<_> = text.lines().map(truth).collect();
                            assert_eq!(answers, expected, "{file} with seed {seed}");
                            if text == current() {
                                return stale;
                            }
                        }
                        Err(_) => {
                            stale += 1;
                            sleep(Duration::from_millis(1)).await;
                        }
                    }
                }
            })
        });
        let resolvers: Vec<_> = resolvers.collect();
        for _ in 0..30 {
            sleep(Duration::from_millis(rng.u64(..4))).await;
            let (file, content) = (&files[rng.usize(..files.len())], document(&mut rng));
            texts.lock().unwrap().insert(file.clone(), content.clone());
            client.sync([text(file, &content)]).await;
        }
        for resolver in resolvers {
            stale += resolver.await.unwrap();
        }

        drop(client);
        let seen = finish(server).await;
        assert_eq!(seen.broken_rules, [""; 0]);
        assert!(seen.most_in_flight <= WINDOW, "{seen:?}");
        total.most_in_flight = total.most_in_flight.max(seen.most_in_flight);
        total.refused += seen.refused;
        total.questions_answered += seen.questions_answered;
    }
    // Make sure that the chaos really happened.
    assert!(total.most_in_flight > WINDOW / 2, "{total:?}");
    assert!(
        total.refused > 500 && total.questions_answered > 0 && stale > 0,
        "{total:?}, {stale} stale"
    );
}

#[tokio::test]
async fn a_crash_is_reported_and_can_be_recovered_from() {
    let mut rng = fastrand::Rng::with_seed(7);
    let (file, content) = (RelPath::new("a.rs"), document(&mut rng));
    let (client, server) =
        connect(Script { die_after: Some(30), ..Script::default() }, Limits::default()).await;
    client.sync([text(&file, &content)]).await;
    let mut answers = client.definitions(&batch(&file, &content)).await.unwrap();
    finish(server).await;

    let expected: Vec<_> = content.lines().map(truth).collect();
    let gone = Answer::Failed(Failure::Gone);
    let lost: Vec<usize> = (0..answers.len()).filter(|&i| answers[i] == gone).collect();
    assert!(
        !lost.is_empty() && lost.len() < answers.len(),
        "{} of {} lost",
        lost.len(),
        answers.len()
    );
    assert!((0..answers.len()).all(|i| answers[i] == expected[i] || answers[i] == gone));
    assert!(client.status().borrow().gone.is_some());
    // Nothing hangs afterwards.
    assert_eq!(client.definitions(&batch(&file, "1")).await.unwrap(), [gone]);

    let (client, _server) = connect(Script::default(), Limits::default()).await;
    client.sync([text(&file, &content)]).await;
    let mut again = batch(&file, &content);
    again.positions = lost.iter().map(|&i| again.positions[i]).collect();
    for (i, answer) in lost.into_iter().zip(client.definitions(&again).await.unwrap()) {
        answers[i] = answer;
    }
    assert_eq!(answers, expected);
}

#[tokio::test]
async fn giving_up_is_not_the_same_as_finding_nothing() {
    let limits = Limits { attempts: 4, timeout: Duration::from_millis(100), ..Limits::default() };
    let (client, server) = connect(Script::default(), limits).await;
    let (file, content) = (RelPath::new("a.rs"), "5\nbusy\nhang\nnothing");
    client.sync([text(&file, content)]).await;
    let answers = client.definitions(&batch(&file, content)).await.unwrap();
    assert_eq!(answers[0], truth("5"));
    assert!(
        matches!(answers[1], Answer::Failed(Failure::Refused { code: -32802, .. })),
        "{:?}",
        answers[1]
    );
    assert_eq!(answers[2], Answer::Failed(Failure::TimedOut));
    assert_eq!(answers[3], Answer::NotFound);

    drop(client);
    let seen = finish(server).await;
    assert_eq!((seen.refused, seen.cancelled), (4, 1), "{seen:?}");
}

/// Asked too early, this server would deny that anything exists.
#[tokio::test]
async fn waits_until_the_workspace_is_loaded() {
    let warnings = [(false, "missing dependency"), (true, "a.csproj has unresolved dependencies")];
    for (terse, warning) in warnings {
        let loading = Some(Duration::from_millis(100));
        let (client, _server) =
            connect(Script { loading, terse, ..Script::default() }, Limits::default()).await;
        let file = RelPath::new("a.rs");
        client.sync([text(&file, "5")]).await;
        assert_eq!(client.definitions(&batch(&file, "5")).await.unwrap(), [truth("5")]);
        assert_eq!(client.status().borrow().problems, [warning]);
    }
}

/// A changed manifest makes servers load everything again. In the meantime they
/// deny things that they knew a moment ago.
#[tokio::test]
async fn does_not_believe_a_server_that_is_reloading() {
    let script = Script {
        loading: Some(Duration::from_millis(30)),
        reload_after: Some(100),
        ..Script::default()
    };
    let (client, _server) = connect(script, Limits::default()).await;
    let (file, content) = (RelPath::new("a.rs"), vec!["5"; 400].join("\n"));
    client.sync([text(&file, &content)]).await;
    assert_eq!(client.definitions(&batch(&file, &content)).await.unwrap(), vec![truth("5"); 400]);
}

#[tokio::test]
async fn refuses_positions_from_an_unknown_version() {
    let (client, _server) = connect(Script::default(), Limits::default()).await;
    let file = RelPath::new("a.rs");
    assert!(client.definitions(&batch(&file, "5")).await.is_err(), "never declared");
    client.sync([text(&file, "5")]).await;
    assert!(client.definitions(&batch(&file, "6")).await.is_err(), "another version");
    client.sync([Change::Disk { file: file.clone(), text: "6".into() }]).await;
    assert_eq!(
        client.definitions(&batch(&file, "6")).await.unwrap(),
        [truth("6")],
        "right from the start"
    );
    assert!(client.definitions(&batch(&file, "5")).await.is_err(), "closed, and different on disk");
}

#[tokio::test]
async fn says_nothing_about_a_text_that_is_known() {
    let (client, server) = connect(Script::default(), Limits::default()).await;
    let file = RelPath::new("a.rs");
    let on_disk = |text: &str| Change::Disk { file: file.clone(), text: text.into() };
    // TypeScript's server would go through the whole project again.
    client.sync([on_disk("5"), text(&file, "5"), text(&file, "5"), on_disk("5")]).await;
    client.sync([text(&file, "6"), text(&file, "7"), on_disk("5"), on_disk("5")]).await;
    assert_eq!(client.definitions(&batch(&file, "5")).await.unwrap(), [truth("5")]);
    drop(client);
    let expected = ["Open", "Close", "Open", "Change", "Change", "Close"];
    assert_eq!(finish(server).await.told, expected);
}

#[tokio::test]
async fn hears_what_happens_on_the_disk() {
    let (client, server) = connect(Script::default(), Limits::default()).await;
    let [a, b, c] = ["a.rs", "b.rs", "c.rs"].map(RelPath::new);
    client.sync([text(&a, "5"), Change::Disk { file: b.clone(), text: "5".into() }]).await;
    client.notice([]).await;
    client.notice([(&a, Event::Changed), (&b, Event::Deleted), (&c, Event::Created)]).await;
    // It goes on with the text that it has until it gets another one.
    assert_eq!(client.definitions(&batch(&a, "5")).await.unwrap(), [truth("5")]);
    client.sync([&a, &b].map(|file| Change::Gone { file: file.clone() })).await;
    for file in [&a, &b] {
        assert!(client.definitions(&batch(file, "5")).await.is_err(), "nobody knows it any more");
    }
    // It can come back.
    client.sync([text(&a, "6")]).await;
    assert_eq!(client.definitions(&batch(&a, "6")).await.unwrap(), [truth("6")]);
    drop(client);
    let seen = finish(server).await;
    assert_eq!(seen.told, ["Open", "a.rs 2", "b.rs 3", "c.rs 1", "Close", "Open"]);
    assert_eq!(seen.broken_rules, [""; 0]);
}

#[tokio::test]
async fn a_stream_of_garbage_is_an_error_at_once() {
    let workspace = Workspace::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let settings = Settings::default();
    let input = &b"error: this component is not installed\n"[..];
    let result =
        Client::connect(input, tokio::io::sink(), workspace, settings, Limits::default()).await;
    assert!(matches!(result, Err(StartError::Initialize { failure: Failure::Gone, .. })));
}
