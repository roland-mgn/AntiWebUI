//! KDE KIO / `kuiserver` job tracker daemon: owns both `org.kde.kuiserver` and
//! `org.kde.JobViewServer` on the session bus and exposes `org.kde.kuiserver`,
//! `org.kde.JobViewServerV2`, and legacy `org.kde.JobViewServer` at `/JobViewServer`, plus
//! `org.kde.JobViewV3` + `org.kde.JobViewV2` at `/JobViewServer/JobView_<id>`.

use crate::ServiceError;
use crate::dbus::{self, Props, string};
use anti_webui_core::shared::{SharedSignal, shared_signal};
use futures_lite::StreamExt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::Connection;
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

const KUISERVER_NAME: &str = "org.kde.kuiserver";
const JOBVIEW_NAME: &str = "org.kde.JobViewServer";
const SERVER_PATH: &str = "/JobViewServer";

/// Bit field values from `kf6_org.kde.JobViewServer.xml`.
pub const CAP_CANCEL: i32 = 0x0001;
pub const CAP_SUSPEND: i32 = 0x0002;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Suspended,
    Finished {
        error_code: u32,
        error_message: String,
    },
}

/// A KDE KIO / `KJob` progress view registered with `org.kde.kuiserver`.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: u32,
    pub desktop_entry: String,
    pub app_name: String,
    pub app_icon: String,
    pub title: String,
    pub info_message: String,
    pub label1_name: String,
    pub label1_value: String,
    pub label2_name: String,
    pub label2_value: String,
    pub dest_url: Option<String>,
    pub percent: Option<u8>,
    pub processed_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub processed_files: Option<u64>,
    pub total_files: Option<u64>,
    pub processed_dirs: Option<u64>,
    pub total_dirs: Option<u64>,
    pub processed_items: Option<u64>,
    pub total_items: Option<u64>,
    pub speed: Option<u64>,
    pub elapsed_ms: Option<u64>,
    pub can_cancel: bool,
    pub can_suspend: bool,
    pub state: JobState,
    explicit_percent: bool,
    last_error_code: u32,
    sender: Option<String>,
}

impl Job {
    fn new(
        id: u32,
        desktop_entry: String,
        app_name: String,
        app_icon: String,
        capabilities: i32,
        sender: Option<String>,
    ) -> Self {
        Self {
            id,
            desktop_entry,
            app_name,
            app_icon,
            title: String::new(),
            info_message: String::new(),
            label1_name: String::new(),
            label1_value: String::new(),
            label2_name: String::new(),
            label2_value: String::new(),
            dest_url: None,
            percent: None,
            processed_bytes: None,
            total_bytes: None,
            processed_files: None,
            total_files: None,
            processed_dirs: None,
            total_dirs: None,
            processed_items: None,
            total_items: None,
            speed: None,
            elapsed_ms: None,
            can_cancel: (capabilities & CAP_CANCEL) != 0,
            can_suspend: (capabilities & CAP_SUSPEND) != 0,
            state: JobState::Running,
            explicit_percent: false,
            last_error_code: 0,
            sender,
        }
    }

    fn path(&self) -> String {
        job_path(self.id)
    }

    /// Asks the owning client to pause the job.
    pub fn suspend(&self) {
        if let Some(server) = server() {
            server.emit_control(self.id, ControlSignal::Suspend);
        }
    }

    /// Asks the owning client to resume the job.
    pub fn resume(&self) {
        if let Some(server) = server() {
            server.emit_control(self.id, ControlSignal::Resume);
        }
    }

    /// Asks the owning client to cancel the job.
    pub fn cancel(&self) {
        if let Some(server) = server() {
            server.emit_control(self.id, ControlSignal::Cancel);
        }
    }
}

#[derive(Clone, Copy)]
enum ControlSignal {
    Suspend,
    Resume,
    Cancel,
}

fn job_path(id: u32) -> String {
    format!("{SERVER_PATH}/JobView_{id}")
}

/// The `org.kde.kuiserver` / `org.kde.JobViewServer` job tracker daemon. Cheap to clone;
/// reading tracks, on any thread.
#[derive(Clone, Debug)]
pub struct JobServer(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    conn: Connection,
    list: SharedSignal<Vec<Job>>,
    active_owner: SharedSignal<bool>,
    enabled: AtomicBool,
    syncing: AtomicBool,
    next: AtomicU32,
}

static SERVER: Mutex<Option<JobServer>> = Mutex::new(None);

fn server() -> Option<Arc<Inner>> {
    SERVER.lock().ok()?.as_ref().map(|s| s.0.clone())
}

/// Initializes (or returns) the singleton KDE job server without claiming bus names yet.
/// Call [`JobServer::set_enabled`] to claim or release `org.kde.JobViewServer` and
/// `org.kde.kuiserver`.
pub fn job_server() -> Result<JobServer, ServiceError> {
    let mut slot = SERVER.lock().map_err(|_| ServiceError::Unavailable)?;
    if let Some(s) = slot.as_ref() {
        return Ok(s.clone());
    }
    let (tx, rx) = channel();
    dbus::spawn(async move {
        let _ = tx.send(start().await);
    });
    let server = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| ServiceError::Failed("the bus didn't answer".into()))??;
    *slot = Some(server.clone());
    Ok(server)
}

async fn start() -> Result<JobServer, ServiceError> {
    let conn = dbus::session().await?;
    let inner = Arc::new(Inner {
        conn: conn.clone(),
        list: shared_signal(Vec::new()),
        active_owner: shared_signal(false),
        enabled: AtomicBool::new(false),
        syncing: AtomicBool::new(false),
        next: AtomicU32::new(1),
    });

    let objects = conn.object_server();
    objects
        .at(SERVER_PATH, ServerKuiserver(inner.clone()))
        .await
        .map_err(dbus::failed)?;
    objects
        .at(SERVER_PATH, ServerV2(inner.clone()))
        .await
        .map_err(dbus::failed)?;
    objects
        .at(SERVER_PATH, ServerV1(inner.clone()))
        .await
        .map_err(dbus::failed)?;

    // Purge live jobs if a client exits or crashes without calling `terminate`.
    let watch_inner = Arc::downgrade(&inner);
    let watch_conn = conn.clone();
    dbus::spawn(async move {
        let Ok(dbus) = DBusProxy::new(&watch_conn).await else {
            return;
        };
        let Ok(mut stream) = dbus.receive_name_owner_changed().await else {
            return;
        };
        while let Some(changed) = stream.next().await {
            let Some(inner) = watch_inner.upgrade() else {
                return;
            };
            let Ok(args) = changed.args() else {
                continue;
            };
            if args.new_owner().is_none() {
                inner.purge_sender(args.name().as_str());
            }
        }
    });

    Ok(JobServer(inner))
}

impl JobServer {
    /// Claims (`true`) or releases (`false`) `org.kde.JobViewServer` and `org.kde.kuiserver` on
    /// the session bus.
    pub fn set_enabled(&self, enabled: bool) {
        let prev = self.0.enabled.swap(enabled, Ordering::SeqCst);
        if prev == enabled {
            return;
        }
        if self.0.syncing.swap(true, Ordering::SeqCst) {
            return;
        }
        let inner = self.0.clone();
        dbus::spawn(async move {
            sync_bus_names(inner).await;
        });
    }

    /// Whether this server currently owns both `org.kde.JobViewServer` and `org.kde.kuiserver`.
    pub fn is_owner(&self) -> bool {
        self.0.active_owner.get()
    }

    /// All tracked jobs (running, suspended, and finished until dismissed).
    pub fn jobs(&self) -> Vec<Job> {
        self.0.list.get()
    }

    /// Removes a finished (or stale) job from the list.
    pub fn dismiss(&self, id: u32) {
        let had = self.0.list.with_untracked(|l| l.iter().any(|j| j.id == id));
        if !had {
            return;
        }
        self.0.list.update(|l| l.retain(|j| j.id != id));
        let inner = self.0.clone();
        dbus::spawn(async move {
            inner.unregister_view(id).await;
        });
    }
}

impl Inner {
    async fn register_job(
        &self,
        mut job: Job,
        hints: Option<&Props>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        if let Some(h) = hints {
            apply_v3_props(&mut job, h);
        }
        let id = job.id;
        let path_str = job.path();
        let path = OwnedObjectPath::try_from(path_str.as_str())
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let objects = self.conn.object_server();
        objects
            .at(
                path_str.as_str(),
                ViewV3 {
                    inner: self.clone_arc(),
                    id,
                },
            )
            .await?;
        objects
            .at(
                path_str.as_str(),
                ViewV2 {
                    inner: self.clone_arc(),
                    id,
                },
            )
            .await?;
        self.list.update(|l| l.push(job));
        Ok(path)
    }

    fn clone_arc(&self) -> Arc<Inner> {
        // Re-fetch from global singleton to keep Arc alive without storing a Weak cycle.
        server().expect("job server initialized")
    }

    async fn unregister_view(&self, id: u32) {
        let path = job_path(id);
        let objects = self.conn.object_server();
        let _ = objects.remove::<ViewV3, _>(path.as_str()).await;
        let _ = objects.remove::<ViewV2, _>(path.as_str()).await;
    }

    fn update_job(&self, id: u32, f: impl FnOnce(&mut Job)) {
        self.list.update(|l| {
            if let Some(job) = l.iter_mut().find(|j| j.id == id) {
                f(job);
            }
        });
    }

    fn finish_job(&self, id: u32, error_code: u32, error_message: String, hints: Option<&Props>) {
        let mut found = false;
        self.list.update(|l| {
            if let Some(job) = l.iter_mut().find(|j| j.id == id) {
                if let Some(h) = hints {
                    apply_v3_props(job, h);
                }
                if error_code == 0 && job.percent.is_none() {
                    job.percent = Some(100);
                }
                job.state = JobState::Finished {
                    error_code,
                    error_message,
                };
                found = true;
            }
        });
        if found {
            let conn = self.conn.clone();
            let path = job_path(id);
            dbus::spawn(async move {
                let objects = conn.object_server();
                let _ = objects.remove::<ViewV3, _>(path.as_str()).await;
                let _ = objects.remove::<ViewV2, _>(path.as_str()).await;
            });
        }
    }

    fn purge_sender(&self, sender: &str) {
        let ids: Vec<u32> = self.list.with_untracked(|l| {
            l.iter()
                .filter(|j| {
                    j.sender.as_deref() == Some(sender)
                        && !matches!(j.state, JobState::Finished { .. })
                })
                .map(|j| j.id)
                .collect()
        });
        if ids.is_empty() {
            return;
        }
        self.list.update(|l| l.retain(|j| !ids.contains(&j.id)));
        let conn = self.conn.clone();
        dbus::spawn(async move {
            let objects = conn.object_server();
            for id in ids {
                let path = job_path(id);
                let _ = objects.remove::<ViewV3, _>(path.as_str()).await;
                let _ = objects.remove::<ViewV2, _>(path.as_str()).await;
            }
        });
    }

    fn emit_control(&self, id: u32, sig: ControlSignal) {
        let conn = self.conn.clone();
        let path = job_path(id);
        dbus::spawn(async move {
            let Ok(emitter) = SignalEmitter::new(&conn, path.as_str()) else {
                return;
            };
            match sig {
                ControlSignal::Suspend => {
                    let _ = ViewV3::suspend_requested(&emitter).await;
                    let _ = ViewV2::suspend_requested(&emitter).await;
                }
                ControlSignal::Resume => {
                    let _ = ViewV3::resume_requested(&emitter).await;
                    let _ = ViewV2::resume_requested(&emitter).await;
                }
                ControlSignal::Cancel => {
                    let _ = ViewV3::cancel_requested(&emitter).await;
                    let _ = ViewV2::cancel_requested(&emitter).await;
                }
            }
        });
    }
}

async fn emit_requires_job_tracker(conn: &Connection, requires: bool) {
    if let Ok(emitter) = SignalEmitter::new(conn, SERVER_PATH) {
        let _ = ServerKuiserver::requires_job_tracker_changed(&emitter, requires).await;
    }
}

async fn sync_bus_names(inner: Arc<Inner>) {
    loop {
        let want = inner.enabled.load(Ordering::SeqCst);
        if want {
            if !inner.active_owner.with_untracked(|v| *v) {
                // Claim `org.kde.JobViewServer` first so it is already owned when
                // `KDynamicJobTracker` notices `org.kde.kuiserver` appear.
                let jv_res = inner
                    .conn
                    .request_name_with_flags(JOBVIEW_NAME, RequestNameFlags::DoNotQueue.into())
                    .await;
                let jv_owned = matches!(
                    jv_res,
                    Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner)
                );
                if jv_owned {
                    let ks_res = inner
                        .conn
                        .request_name_with_flags(
                            KUISERVER_NAME,
                            RequestNameFlags::DoNotQueue.into(),
                        )
                        .await;
                    let ks_owned = matches!(
                        ks_res,
                        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner)
                    );
                    if ks_owned {
                        inner.active_owner.set(true);
                        if inner.enabled.load(Ordering::SeqCst) {
                            emit_requires_job_tracker(&inner.conn, false).await;
                        }
                    } else {
                        let _ = inner.conn.release_name(JOBVIEW_NAME).await;
                        inner.active_owner.set(false);
                    }
                } else {
                    inner.active_owner.set(false);
                }
            }
        } else {
            if inner.active_owner.with_untracked(|v| *v) {
                emit_requires_job_tracker(&inner.conn, true).await;
            }
            // Release `org.kde.kuiserver` before `org.kde.JobViewServer`.
            let _ = inner.conn.release_name(KUISERVER_NAME).await;
            let _ = inner.conn.release_name(JOBVIEW_NAME).await;
            inner.active_owner.set(false);
            let removed: Vec<u32> = inner
                .list
                .with_untracked(|l| l.iter().map(|j| j.id).collect());
            inner.list.set(Vec::new());
            for id in removed {
                inner.unregister_view(id).await;
            }
        }

        if inner.enabled.load(Ordering::SeqCst) == want {
            inner.syncing.store(false, Ordering::SeqCst);
            if inner.enabled.load(Ordering::SeqCst) == want
                || inner.syncing.swap(true, Ordering::SeqCst)
            {
                return;
            }
        }
    }
}

struct ServerKuiserver(Arc<Inner>);

#[zbus::interface(name = "org.kde.kuiserver")]
impl ServerKuiserver {
    #[zbus(name = "requiresJobTracker")]
    fn requires_job_tracker(&self) -> bool {
        !self.0.enabled.load(Ordering::SeqCst)
    }

    #[zbus(name = "registerService")]
    fn register_service(&self, _service: String, _object_path: String) {}

    #[zbus(name = "emitJobUrlsChanged")]
    async fn emit_job_urls_changed(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let urls: Vec<String> = self.0.list.with_untracked(|l| {
            l.iter()
                .filter(|j| !matches!(j.state, JobState::Finished { .. }))
                .filter_map(|j| j.dest_url.clone())
                .collect()
        });
        let _ = Self::job_urls_changed(&emitter, urls).await;
        Ok(())
    }

    #[zbus(signal, name = "requiresJobTrackerChanged")]
    async fn requires_job_tracker_changed(
        emitter: &SignalEmitter<'_>,
        requires_job_tracker: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal, name = "jobUrlsChanged")]
    async fn job_urls_changed(emitter: &SignalEmitter<'_>, urls: Vec<String>) -> zbus::Result<()>;
}

struct ServerV2(Arc<Inner>);

#[zbus::interface(name = "org.kde.JobViewServerV2")]
impl ServerV2 {
    #[zbus(name = "requestView")]
    async fn request_view(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        desktop_entry: String,
        capabilities: i32,
        hints: Props,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let sender = hdr.sender().map(|s| s.to_string());
        let app_name = string(&hints, "appName");
        let app_icon = string(&hints, "appIconName");
        let job = Job::new(
            id,
            desktop_entry.clone(),
            if app_name.is_empty() {
                desktop_entry
            } else {
                app_name
            },
            app_icon,
            capabilities,
            sender,
        );
        self.0.register_job(job, Some(&hints)).await
    }
}

struct ServerV1(Arc<Inner>);

#[zbus::interface(name = "org.kde.JobViewServer")]
impl ServerV1 {
    #[zbus(name = "requestView")]
    async fn request_view(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        app_name: String,
        app_icon_name: String,
        capabilities: i32,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let sender = hdr.sender().map(|s| s.to_string());
        let job = Job::new(
            id,
            app_name.clone(),
            app_name,
            app_icon_name,
            capabilities,
            sender,
        );
        self.0.register_job(job, None).await
    }
}

struct ViewV3 {
    inner: Arc<Inner>,
    id: u32,
}

#[zbus::interface(name = "org.kde.JobViewV3")]
impl ViewV3 {
    #[zbus(name = "update")]
    fn update(&self, properties: Props) {
        self.inner.update_job(self.id, |job| {
            apply_v3_props(job, &properties);
        });
    }

    #[zbus(name = "terminate")]
    fn terminate(&self, error_code: u32, error_message: String, hints: Props) {
        self.inner
            .finish_job(self.id, error_code, error_message, Some(&hints));
    }

    #[zbus(signal, name = "updateRequested")]
    async fn update_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "suspendRequested")]
    async fn suspend_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "resumeRequested")]
    async fn resume_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "cancelRequested")]
    async fn cancel_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

struct ViewV2 {
    inner: Arc<Inner>,
    id: u32,
}

#[zbus::interface(name = "org.kde.JobViewV2")]
impl ViewV2 {
    #[zbus(name = "setError")]
    fn set_error(&self, error_code: u32) {
        self.inner.update_job(self.id, |job| {
            job.last_error_code = error_code;
        });
    }

    #[zbus(name = "terminate")]
    fn terminate(&self, error_message: String) {
        let stored_code = self.inner.list.with_untracked(|l| {
            l.iter()
                .find(|j| j.id == self.id)
                .map_or(0, |j| j.last_error_code)
        });
        let error_code = if stored_code != 0 {
            stored_code
        } else {
            u32::from(!error_message.is_empty())
        };
        self.inner
            .finish_job(self.id, error_code, error_message, None);
    }

    #[zbus(name = "setSuspended")]
    fn set_suspended(&self, suspended: bool) {
        self.inner.update_job(self.id, |job| {
            apply_suspended(job, suspended);
        });
    }

    #[zbus(name = "setTotalAmount")]
    fn set_total_amount(&self, amount: u64, unit: String) {
        self.inner.update_job(self.id, |job| {
            apply_amount(job, amount, &unit, true);
        });
    }

    #[zbus(name = "setProcessedAmount")]
    fn set_processed_amount(&self, amount: u64, unit: String) {
        self.inner.update_job(self.id, |job| {
            apply_amount(job, amount, &unit, false);
        });
    }

    #[zbus(name = "setPercent")]
    fn set_percent(&self, percent: u32) {
        self.inner.update_job(self.id, |job| {
            let p = percent.min(100) as u8;
            job.percent = Some(p);
            job.explicit_percent = p > 0;
        });
    }

    #[zbus(name = "setSpeed")]
    fn set_speed(&self, bytes_per_second: u64) {
        self.inner.update_job(self.id, |job| {
            job.speed = Some(bytes_per_second);
        });
    }

    #[zbus(name = "setElapsedTime")]
    fn set_elapsed_time(&self, elapsed_time: u64) {
        self.inner.update_job(self.id, |job| {
            job.elapsed_ms = Some(elapsed_time);
        });
    }

    #[zbus(name = "setInfoMessage")]
    fn set_info_message(&self, message: String) {
        self.inner.update_job(self.id, |job| {
            job.info_message = message;
        });
    }

    #[zbus(name = "setDescriptionField")]
    fn set_description_field(&self, number: u32, name: String, value: String) -> bool {
        self.inner.update_job(self.id, |job| match number {
            0 => {
                job.label1_name = name;
                job.label1_value = value;
            }
            1 => {
                job.label2_name = name;
                job.label2_value = value;
            }
            _ => {}
        });
        number <= 1
    }

    #[zbus(name = "clearDescriptionField")]
    fn clear_description_field(&self, number: u32) {
        self.inner.update_job(self.id, |job| match number {
            0 => {
                job.label1_name.clear();
                job.label1_value.clear();
            }
            1 => {
                job.label2_name.clear();
                job.label2_value.clear();
            }
            _ => {}
        });
    }

    #[zbus(name = "setDestUrl")]
    fn set_dest_url(&self, dest_url: OwnedValue) {
        if let Some(s) = value_as_string(&dest_url) {
            self.inner.update_job(self.id, |job| {
                job.dest_url = (!s.is_empty()).then_some(s);
            });
        }
    }

    #[zbus(signal, name = "suspendRequested")]
    async fn suspend_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "resumeRequested")]
    async fn resume_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "cancelRequested")]
    async fn cancel_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

fn u64_prop(props: &Props, key: &str) -> Option<u64> {
    let v = props.get(key)?;
    u64::try_from(v.clone())
        .or_else(|_| i64::try_from(v.clone()).map(|n| n.max(0) as u64))
        .or_else(|_| u32::try_from(v.clone()).map(u64::from))
        .or_else(|_| i32::try_from(v.clone()).map(|n| n.max(0) as u64))
        .ok()
}

fn bool_prop(props: &Props, key: &str) -> Option<bool> {
    bool::try_from(props.get(key)?.clone()).ok()
}

fn value_as_string(v: &OwnedValue) -> Option<String> {
    String::try_from(v.clone()).ok().or_else(|| {
        let s: zbus::zvariant::Str<'_> = v.downcast_ref().ok()?;
        Some(s.as_str().to_owned())
    })
}

fn apply_suspended(job: &mut Job, suspended: bool) {
    if matches!(job.state, JobState::Finished { .. }) {
        return;
    }
    job.state = if suspended {
        JobState::Suspended
    } else {
        JobState::Running
    };
}

fn apply_amount(job: &mut Job, amount: u64, unit: &str, is_total: bool) {
    match (unit.to_ascii_lowercase().as_str(), is_total) {
        ("bytes", true) => job.total_bytes = Some(amount),
        ("bytes", false) => job.processed_bytes = Some(amount),
        ("files", true) => job.total_files = Some(amount),
        ("files", false) => job.processed_files = Some(amount),
        ("dirs" | "directories", true) => job.total_dirs = Some(amount),
        ("dirs" | "directories", false) => job.processed_dirs = Some(amount),
        ("items", true) => job.total_items = Some(amount),
        ("items", false) => job.processed_items = Some(amount),
        _ => {}
    }
    recompute_percent_if_missing(job);
}

fn recompute_percent_if_missing(job: &mut Job) {
    let ratio = |done: Option<u64>, total: Option<u64>| -> Option<u8> {
        let (d, t) = (done?, total?);
        if t == 0 {
            return None;
        }
        Some(((d.min(t) as f64 / t as f64) * 100.0).round() as u8)
    };
    let derived = ratio(job.processed_bytes, job.total_bytes)
        .or_else(|| ratio(job.processed_files, job.total_files))
        .or_else(|| ratio(job.processed_items, job.total_items));
    if let Some(p) = derived
        && (!job.explicit_percent || (job.percent == Some(0) && p > 0))
    {
        job.percent = Some(p);
    }
}

fn apply_v3_props(job: &mut Job, props: &Props) {
    let set_str = |key: &str, target: &mut String| {
        if let Some(s) = props.get(key).and_then(value_as_string) {
            *target = s;
        }
    };
    set_str("title", &mut job.title);
    set_str("infoMessage", &mut job.info_message);
    set_str("descriptionLabel1", &mut job.label1_name);
    set_str("descriptionValue1", &mut job.label1_value);
    set_str("descriptionLabel2", &mut job.label2_name);
    set_str("descriptionValue2", &mut job.label2_value);
    if let Some(url) = props.get("destUrl").and_then(value_as_string) {
        job.dest_url = (!url.is_empty()).then_some(url);
    }
    if let Some(p) = u64_prop(props, "percent") {
        let p = p.min(100) as u8;
        job.percent = Some(p);
        if p > 0 {
            job.explicit_percent = true;
        }
    }
    if let Some(s) = u64_prop(props, "speed") {
        job.speed = Some(s);
    }
    if let Some(e) = u64_prop(props, "elapsedTime") {
        job.elapsed_ms = Some(e);
    }
    if let Some(b) = u64_prop(props, "totalBytes") {
        job.total_bytes = Some(b);
    }
    if let Some(b) = u64_prop(props, "processedBytes") {
        job.processed_bytes = Some(b);
    }
    if let Some(f) = u64_prop(props, "totalFiles") {
        job.total_files = Some(f);
    }
    if let Some(f) = u64_prop(props, "processedFiles") {
        job.processed_files = Some(f);
    }
    if let Some(d) = u64_prop(props, "totalDirectories") {
        job.total_dirs = Some(d);
    }
    if let Some(d) = u64_prop(props, "processedDirectories") {
        job.processed_dirs = Some(d);
    }
    if let Some(i) = u64_prop(props, "totalItems") {
        job.total_items = Some(i);
    }
    if let Some(i) = u64_prop(props, "processedItems") {
        job.processed_items = Some(i);
    }
    if let Some(suspended) = bool_prop(props, "suspended") {
        apply_suspended(job, suspended);
    }
    if let Some(code) = u64_prop(props, "errorCode")
        && code != 0
    {
        let msg = props
            .get("errorMessage")
            .and_then(value_as_string)
            .unwrap_or_default();
        job.state = JobState::Finished {
            error_code: code as u32,
            error_message: msg,
        };
    }
    if bool_prop(props, "terminated") == Some(true)
        && !matches!(job.state, JobState::Finished { .. })
    {
        let code = u64_prop(props, "errorCode").unwrap_or(0) as u32;
        let msg = props
            .get("errorMessage")
            .and_then(value_as_string)
            .unwrap_or_default();
        if code == 0 && job.percent.is_none() {
            job.percent = Some(100);
        }
        job.state = JobState::Finished {
            error_code: code,
            error_message: msg,
        };
    }
    recompute_percent_if_missing(job);
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn prop_map(entries: Vec<(&str, Value<'_>)>) -> Props {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.try_to_owned().unwrap()))
            .collect()
    }

    #[test]
    fn decodes_capabilities_and_applies_v3_update_properties() {
        let mut job = Job::new(
            1,
            "org.kde.dolphin".into(),
            "Dolphin".into(),
            "system-file-manager".into(),
            CAP_CANCEL | CAP_SUSPEND,
            Some(":1.42".into()),
        );
        assert!(job.can_cancel);
        assert!(job.can_suspend);
        assert_eq!(job.state, JobState::Running);

        let props = prop_map(vec![
            ("title", Value::from("Copying")),
            ("infoMessage", Value::from("12 of 24 files")),
            ("descriptionLabel1", Value::from("Source")),
            ("descriptionValue1", Value::from("/tmp/a.iso")),
            ("descriptionLabel2", Value::from("Destination")),
            ("descriptionValue2", Value::from("/home/user/Downloads")),
            ("destUrl", Value::from("file:///home/user/Downloads/a.iso")),
            ("totalBytes", Value::from(1000_u64)),
            ("processedBytes", Value::from(450_u64)),
            ("speed", Value::from(52_428_800_u64)),
            ("totalFiles", Value::from(24_u64)),
            ("processedFiles", Value::from(12_u64)),
            ("suspended", Value::from(true)),
        ]);
        apply_v3_props(&mut job, &props);

        assert_eq!(job.title, "Copying");
        assert_eq!(job.info_message, "12 of 24 files");
        assert_eq!(job.label1_value, "/tmp/a.iso");
        assert_eq!(job.label2_value, "/home/user/Downloads");
        assert_eq!(
            job.dest_url.as_deref(),
            Some("file:///home/user/Downloads/a.iso")
        );
        assert_eq!(job.total_bytes, Some(1000));
        assert_eq!(job.processed_bytes, Some(450));
        assert_eq!(job.percent, Some(45));
        assert_eq!(job.speed, Some(52_428_800));
        assert_eq!(job.state, JobState::Suspended);
    }

    #[test]
    fn v2_amount_units_derive_percent_and_preserve_explicit_percent() {
        let mut job = Job::new(2, "ark".into(), "Ark".into(), "".into(), CAP_CANCEL, None);
        assert!(job.can_cancel);
        assert!(!job.can_suspend);

        apply_amount(&mut job, 10, "files", true);
        apply_amount(&mut job, 3, "files", false);
        assert_eq!(job.total_files, Some(10));
        assert_eq!(job.processed_files, Some(3));
        assert_eq!(job.percent, Some(30));

        // Explicit non-zero byte counts update when percent was 0 or missing.
        job.percent = Some(0);
        apply_amount(&mut job, 200, "bytes", true);
        apply_amount(&mut job, 100, "bytes", false);
        assert_eq!(job.percent, Some(50));

        // Explicit non-zero percent is preserved.
        job.percent = Some(77);
        job.explicit_percent = true;
        apply_amount(&mut job, 150, "bytes", false);
        assert_eq!(job.percent, Some(77));
    }

    #[test]
    fn v3_error_code_marks_finished_and_blocks_suspend_overwrite() {
        let mut job = Job::new(
            3,
            "org.kde.dolphin".into(),
            "Dolphin".into(),
            "".into(),
            0,
            None,
        );
        let props = prop_map(vec![
            ("errorCode", Value::from(123_u32)),
            ("errorMessage", Value::from("Disk full")),
            ("suspended", Value::from(true)),
        ]);
        apply_v3_props(&mut job, &props);
        assert_eq!(
            job.state,
            JobState::Finished {
                error_code: 123,
                error_message: "Disk full".into(),
            }
        );
    }

    #[test]
    fn v3_terminated_property_handles_clean_and_cancelled_completion() {
        let mut clean = Job::new(
            4,
            "org.kde.dolphin".into(),
            "Dolphin".into(),
            "".into(),
            0,
            None,
        );
        apply_v3_props(
            &mut clean,
            &prop_map(vec![("terminated", Value::from(true))]),
        );
        assert_eq!(clean.percent, Some(100));
        assert_eq!(
            clean.state,
            JobState::Finished {
                error_code: 0,
                error_message: String::new(),
            }
        );

        let mut cancelled = Job::new(
            5,
            "org.kde.dolphin".into(),
            "Dolphin".into(),
            "".into(),
            CAP_CANCEL,
            None,
        );
        cancelled.percent = Some(42);
        apply_v3_props(
            &mut cancelled,
            &prop_map(vec![
                ("terminated", Value::from(true)),
                ("errorCode", Value::from(1_u32)),
            ]),
        );
        assert_eq!(cancelled.percent, Some(42));
        assert_eq!(
            cancelled.state,
            JobState::Finished {
                error_code: 1,
                error_message: String::new(),
            }
        );
    }
}
