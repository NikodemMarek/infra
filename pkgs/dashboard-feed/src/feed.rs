use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::stream::{select_all, BoxStream};
use futures::StreamExt;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::time::{interval, sleep};

use crate::clients::{read_usage, Forge, Jw, Tm};
use crate::snapshot::{
    join, Day, Input, ListedSession, Mr, Requested, Snapshot, SourceError, TmItem, Usage,
};

const DEBOUNCE: Duration = Duration::from_secs(1);
const FILE_POLL: Duration = Duration::from_secs(2);
const FORGE_SWEEP: Duration = Duration::from_secs(180);
const NATS_RETRY: Duration = Duration::from_secs(10);
const POST_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Config {
    pub hosts: Vec<String>,
    pub server: String,
    pub nats_url: String,
    pub tm_file: PathBuf,
    pub usage_file: PathBuf,
}

#[derive(Clone, Copy)]
struct Pending {
    sessions: bool,
    usage: bool,
    forge: bool,
    todos: bool,
}

impl Pending {
    const NONE: Pending = Pending {
        sessions: false,
        usage: false,
        forge: false,
        todos: false,
    };
    const SESSIONS: Pending = Pending {
        sessions: true,
        ..Pending::NONE
    };
    const USAGE: Pending = Pending {
        usage: true,
        ..Pending::NONE
    };
    const FORGE: Pending = Pending {
        forge: true,
        ..Pending::NONE
    };
    const TODOS: Pending = Pending {
        todos: true,
        ..Pending::NONE
    };
    const STARTUP: Pending = Pending {
        sessions: true,
        usage: true,
        todos: true,
        ..Pending::NONE
    };
    const RECONNECTED: Pending = Pending {
        sessions: true,
        forge: true,
        ..Pending::NONE
    };

    fn merge(&mut self, other: Pending) {
        self.sessions |= other.sessions;
        self.usage |= other.usage;
        self.forge |= other.forge;
        self.todos |= other.todos;
    }
}

#[derive(Default)]
struct HostItems {
    mrs: Vec<Mr>,
    requested: Vec<Requested>,
}

struct Feed {
    config: Config,
    http: ureq::Agent,
    sessions: Vec<ListedSession>,
    todos: Vec<TmItem>,
    usage: Option<Usage>,
    forge: BTreeMap<String, HostItems>,
    errors: BTreeMap<String, String>,
}

fn keep<T>(slot: &mut T, result: Result<T, String>) -> Option<String> {
    match result {
        Ok(value) => {
            *slot = value;
            None
        }
        Err(e) => Some(e),
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Feed {
    fn new(config: Config) -> Feed {
        let http = ureq::Agent::config_builder()
            .timeout_global(Some(POST_TIMEOUT))
            .build()
            .into();
        Feed {
            config,
            http,
            sessions: vec![],
            todos: vec![],
            usage: None,
            forge: BTreeMap::new(),
            errors: BTreeMap::new(),
        }
    }

    fn set_error(&mut self, source: &str, message: Option<String>) {
        match message {
            Some(message) => {
                eprintln!("dashboard-feed: {source}: {message}");
                self.errors.insert(source.to_string(), message);
            }
            None => {
                self.errors.remove(source);
            }
        }
    }

    async fn refresh(&mut self, pending: Pending) {
        if pending.sessions {
            let error = keep(&mut self.sessions, Jw.session_list().await);
            self.set_error("jw session list", error);
        }
        if pending.todos {
            let error = keep(&mut self.todos, Tm.todos().await);
            self.set_error("tm", error);
        }
        if pending.usage {
            let error = keep(&mut self.usage, read_usage(&self.config.usage_file));
            self.set_error("usage file", error);
        }
        if pending.forge {
            self.refresh_forge().await;
        }
    }

    async fn refresh_forge(&mut self) {
        for host in self.config.hosts.clone() {
            let mine = Forge.mine(&host).await;
            let requested = Forge.requested(&host).await;
            let items = self.forge.entry(host.clone()).or_default();
            let failures: Vec<String> = [
                keep(&mut items.mrs, mine),
                keep(&mut items.requested, requested),
            ]
            .into_iter()
            .flatten()
            .collect();
            self.set_error(
                &format!("forge {host}"),
                (!failures.is_empty()).then(|| failures.join("; ")),
            );
        }
    }

    fn snapshot(&self) -> Snapshot {
        let items = || {
            self.config
                .hosts
                .iter()
                .filter_map(|host| self.forge.get(host))
        };
        let now = unix_now();
        join(
            now,
            &Day::local(now),
            Input {
                sessions: self.sessions.clone(),
                mrs: items().flat_map(|i| i.mrs.iter().cloned()).collect(),
                requested: items().flat_map(|i| i.requested.iter().cloned()).collect(),
                todos: self.todos.clone(),
                usage: self.usage.clone(),
                errors: self
                    .errors
                    .iter()
                    .map(|(source, message)| SourceError {
                        source: source.clone(),
                        message: message.clone(),
                    })
                    .collect(),
            },
        )
    }

    async fn post(&self, snapshot: Snapshot) {
        let url = format!("{}/api/dashboard", self.config.server.trim_end_matches('/'));
        let http = self.http.clone();
        let target = url.clone();
        let result = tokio::task::spawn_blocking(move || {
            http.post(target.as_str())
                .send_json(&snapshot)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|result| result);
        if let Err(e) = result {
            eprintln!("dashboard-feed: post {url}: {e}");
        }
    }
}

async fn subscribe(
    client: &async_nats::Client,
    subject: &'static str,
    pending: Pending,
) -> Result<BoxStream<'static, Pending>, String> {
    let subscriber = client.subscribe(subject).await.map_err(|e| e.to_string())?;
    Ok(subscriber.map(move |_| pending).boxed())
}

async fn follow_nats(url: &str, triggers: &UnboundedSender<Pending>) -> Result<(), String> {
    let on_event = triggers.clone();
    let client = async_nats::ConnectOptions::new()
        .event_callback(move |event| {
            let triggers = on_event.clone();
            async move {
                eprintln!("dashboard-feed: nats: {event}");
                if matches!(event, async_nats::Event::Connected) {
                    let _ = triggers.send(Pending::RECONNECTED);
                }
            }
        })
        .connect(url)
        .await
        .map_err(|e| e.to_string())?;
    let mut events = select_all([
        subscribe(&client, "$KV.sessions.>", Pending::SESSIONS).await?,
        subscribe(&client, "events.forge.>", Pending::FORGE).await?,
    ]);
    while let Some(pending) = events.next().await {
        let _ = triggers.send(pending);
    }
    Err("subscriptions ended".to_string())
}

async fn watch_nats(url: String, triggers: UnboundedSender<Pending>) {
    loop {
        if let Err(e) = follow_nats(&url, &triggers).await {
            eprintln!("dashboard-feed: nats {url}: {e}");
        }
        sleep(NATS_RETRY).await;
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

async fn poll_file(path: PathBuf, pending: Pending, triggers: UnboundedSender<Pending>) {
    let mut last = modified(&path);
    let mut ticker = interval(FILE_POLL);
    loop {
        ticker.tick().await;
        let current = modified(&path);
        if current != last {
            last = current;
            let _ = triggers.send(pending);
        }
    }
}

async fn sweep_forge(triggers: UnboundedSender<Pending>) {
    let mut ticker = interval(FORGE_SWEEP);
    loop {
        ticker.tick().await;
        let _ = triggers.send(Pending::FORGE);
    }
}

pub async fn run(config: Config) {
    let (triggers, mut received) = unbounded_channel();
    tokio::spawn(watch_nats(config.nats_url.clone(), triggers.clone()));
    tokio::spawn(poll_file(
        config.tm_file.clone(),
        Pending::TODOS,
        triggers.clone(),
    ));
    tokio::spawn(poll_file(
        config.usage_file.clone(),
        Pending::USAGE,
        triggers.clone(),
    ));
    tokio::spawn(sweep_forge(triggers.clone()));
    let _ = triggers.send(Pending::STARTUP);

    let mut feed = Feed::new(config);
    while let Some(first) = received.recv().await {
        let mut pending = first;
        let debounce = sleep(DEBOUNCE);
        tokio::pin!(debounce);
        loop {
            tokio::select! {
                () = &mut debounce => break,
                Some(more) = received.recv() => pending.merge(more),
            }
        }
        feed.refresh(pending).await;
        let snapshot = feed.snapshot();
        feed.post(snapshot).await;
    }
}
