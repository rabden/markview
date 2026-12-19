//! Images a document links to on the web (README badges, a project's logo):
//! GPUI's image loader fetches them through the app's HTTP client, and GPUI
//! ships none. This one only GETs, on a small fixed pool of worker threads,
//! through the proxy the environment names, and stops reading past a size
//! cap. Settings can turn fetching off altogether.

use std::io::Read as _;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures::channel::oneshot;
use gpui_kit::http_client::http::{HeaderValue, Method};
use gpui_kit::http_client::{AsyncBody, HttpClient, Request, Response, Url, anyhow};

/// No image a document shows is bigger than this.
const MAX_BYTES: u64 = 32 * 1024 * 1024;
/// How many images download at once; the rest wait their turn. A README
/// with hundreds of badges no longer starts hundreds of threads.
const WORKERS: usize = 6;

static ENABLED: AtomicBool = AtomicBool::new(true);

/// Turn fetching pictures from the web on or off (Settings > Reading).
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

type Job = Box<dyn FnOnce() + Send>;

/// The pool's queue; workers start with the first request.
fn queue() -> &'static Mutex<Sender<Job>> {
    static QUEUE: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (sender, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        for ix in 0..WORKERS {
            let receiver = receiver.clone();
            _ = std::thread::Builder::new()
                .name(format!("markview-image-{ix}"))
                .spawn(move || work(&receiver));
        }
        Mutex::new(sender)
    })
}

fn work(receiver: &Mutex<Receiver<Job>>) {
    loop {
        // Hold the lock only to take a job, never while running it.
        let job = match receiver.lock() {
            Ok(receiver) => receiver.recv(),
            Err(_) => return,
        };
        match job {
            Ok(job) => job(),
            Err(_) => return,
        }
    }
}

pub struct ImageFetcher {
    agent: ureq::Agent,
    user_agent: HeaderValue,
}

impl ImageFetcher {
    pub fn new() -> Arc<Self> {
        let user_agent = concat!("markview/", env!("CARGO_PKG_VERSION"));
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .try_proxy_from_env(true)
            .user_agent(user_agent)
            .build();
        Arc::new(Self { agent, user_agent: HeaderValue::from_static(user_agent) })
    }
}

impl HttpClient for ImageFetcher {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.user_agent)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Response<AsyncBody>>> + Send + 'static>> {
        let agent = self.agent.clone();
        let method = request.method().clone();
        let uri = request.uri().to_string();
        let (sender, receiver) = oneshot::channel();
        if !ENABLED.load(Ordering::Relaxed) {
            return Box::pin(async { Err(anyhow!("loading pictures from the web is off in Settings")) });
        }
        let job: Job = Box::new(move || {
            // A request whose document closed meanwhile is skipped.
            if sender.is_canceled() {
                return;
            }
            let _ = sender.send(fetch(&agent, &method, &uri));
        });
        if let Ok(queue) = queue().lock() {
            _ = queue.send(job);
        }
        Box::pin(async move { receiver.await.map_err(|_| anyhow!("the request for an image was dropped"))? })
    }
}

fn fetch(agent: &ureq::Agent, method: &Method, uri: &str) -> anyhow::Result<Response<AsyncBody>> {
    if method != Method::GET {
        return Err(anyhow!("markview only fetches images"));
    }
    let response = match agent.get(uri).call() {
        Ok(response) | Err(ureq::Error::Status(_, response)) => response,
        Err(error) => return Err(error.into()),
    };
    let status = response.status();
    let mut body = Vec::new();
    response.into_reader().take(MAX_BYTES).read_to_end(&mut body)?;
    Ok(Response::builder().status(status).body(AsyncBody::from(body))?)
}
