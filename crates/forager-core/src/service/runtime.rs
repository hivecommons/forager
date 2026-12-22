//! Background service runtime.

use super::{
    ServiceCommand,
    client::{self, ServiceClient},
    relay,
    socket::{self, ServiceSocket, SocketConfig},
    state_machine::{ServiceStateMachine, StartPlan, start_relay},
};
use crate::{
    hive::hivectl::HivectlClient,
    protocol::{AuthToken, Command, Event},
    settings::{hivectl_path, settings_path},
    state::ForagerState,
};
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

/// What the service shares with the handlers of its client connections.
pub struct Shared {
    state_machine: Mutex<ServiceStateMachine>,
    /// Observer events, in the order the commands were handled.
    events: broadcast::Sender<Event>,
    /// Held while hivectl joins a hive, so joins run one at a time without
    /// holding the state lock.
    joining: Mutex<()>,
    /// Held while hivectl starts a relay, so starts run one at a time
    /// without holding the state lock.
    starting: Mutex<()>,
    /// Held while a relay poll has the relay out of the state machine, so
    /// every command (a join's recording step included) waits for it, and
    /// windows that only connect do not.
    polling: Mutex<()>,
}

impl Shared {
    /// The service's current state.
    pub async fn current_state(&self) -> ForagerState {
        self.state_machine.lock().await.current_state().clone()
    }

    /// Handle a command, publishing observer events and returning only the
    /// requester's terminal reply. Hold the lock through publication to keep
    /// observers in command order.
    pub async fn handle(self: &Arc<Self>, cmd: ServiceCommand) -> Event {
        let cmd = match cmd {
            ServiceCommand::JoinHive { hub, address, hive } => {
                return self.join(hub, address, hive).await;
            }
            ServiceCommand::Start => return self.start().await,
            other => other,
        };
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let events = match sm.handle_command(cmd).await {
            Ok(events) => events,
            Err(e) => {
                error!("Command handling error: {}", e);
                return Event::Error {
                    code: "command_failed".into(),
                    text: e.to_string(),
                };
            }
        };
        self.publish(&sm, events)
    }

    /// Start work. Starting a relay runs hivectl — two capabilities reads, a
    /// container launch, the relay's first status — which outlasts the 5 s a
    /// window waits for an ordinary reply, so it runs without the state
    /// lock, the way joins do: other windows keep their answers, and the
    /// outcome is recorded when hivectl is done.
    async fn start(self: &Arc<Self>) -> Event {
        // A window may disappear while hivectl is running. The service must
        // still record the launch and clear relay_starting even if the caller
        // drops its request future.
        let shared = Arc::clone(self);
        match tokio::spawn(async move { shared.start_and_publish().await }).await {
            Ok(event) => event,
            Err(e) => Event::Error {
                code: "RELAY_START_FAILED".into(),
                text: e.to_string(),
            },
        }
    }

    async fn start_and_publish(&self) -> Event {
        let _one_at_a_time = self.starting.lock().await;
        let plan = {
            let _not_while_polling = self.polling.lock().await;
            let mut sm = self.state_machine.lock().await;
            sm.begin_start().await
        };
        let started = match plan {
            StartPlan::Done(events) => {
                let sm = self.state_machine.lock().await;
                return self.publish(&sm, events);
            }
            StartPlan::Relay {
                client,
                profile,
                reserve,
            } => start_relay(client, profile, reserve).await,
        };
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_start(started).await;
        self.publish(&sm, events)
    }

    /// Join a hive. hivectl may take a while, partly over the network, so
    /// it runs without the state lock: other windows keep their answers, and
    /// the state machine re-checks the join when it is recorded.
    async fn join(&self, hub: String, address: Option<String>, hive: String) -> Event {
        let _one_at_a_time = self.joining.lock().await;
        let client = {
            let sm = self.state_machine.lock().await;
            if let Some(refusal) = sm.join_refusal(&hive) {
                return refusal;
            }
            sm.hive_client()
        };
        let result = match client {
            Some(client) => {
                let hive = hive.clone();
                match tokio::task::spawn_blocking(move || {
                    crate::join::join_hive_at(client.as_ref(), &hub, address.as_deref(), &hive)
                })
                .await
                {
                    Ok(result) => Some(result),
                    Err(e) => {
                        return Event::Error {
                            code: "command_failed".into(),
                            text: e.to_string(),
                        };
                    }
                }
            }
            None => None,
        };
        // Recording a join may stop the old hive's relay, so it must not
        // run while a poll has the relay out of the state machine.
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_join(hive, result).await;
        self.publish(&sm, events)
    }

    /// Adopt a relay hivectl already runs for one of the contributor's
    /// profiles, so a relay that outlived a previous service instance — its
    /// detached supervisor kept it taking tasks — is supervised again
    /// instead of consuming quota unsupervised. Runs once, when the service
    /// starts, and only reads hivectl: nothing is started.
    async fn adopt_orphaned_relay(self: &Arc<Self>) {
        // A relay start waits for the adoption, so a Start that arrives
        // while it runs sees the adopted relay instead of starting beside
        // it.
        let _one_at_a_time = self.starting.lock().await;
        let (client, reserve) = {
            let mut sm = self.state_machine.lock().await;
            let Some(adopted) = sm.begin_adopt() else {
                return;
            };
            adopted
        };
        let adopted =
            tokio::task::spawn_blocking(move || relay::adopt_running(client.as_ref(), reserve))
                .await;
        let _not_while_polling = self.polling.lock().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_adopt(adopted).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
    }

    /// Send a command's observer events and pick out its terminal reply.
    fn publish(&self, sm: &ServiceStateMachine, events: Vec<Event>) -> Event {
        let mut snapshot = None;
        let mut reply = None;
        for event in events {
            match event {
                // The first error is the requester's reply. The states and
                // notices after it are still published: a command that fails
                // part of the way (a drain or a stop hivectl refused) changes
                // the state too, and observers must see that.
                error @ (Event::Error { .. } | Event::VersionMismatch { .. }) => {
                    reply.get_or_insert(error);
                }
                Event::State(state) => {
                    if self.events.receiver_count() != 0 {
                        let _ = self.events.send(Event::State(state.clone()));
                    }
                    snapshot = Some(state);
                }
                notice @ Event::Notice { .. } => {
                    let _ = self.events.send(notice);
                }
                answer @ Event::Reply(_) => {
                    reply.get_or_insert(answer);
                }
            }
        }
        reply
            .unwrap_or_else(|| Event::Reply(snapshot.unwrap_or_else(|| sm.current_state().clone())))
    }

    /// Check on the supervised relay and publish what changed.
    /// The status read runs without the state lock, so windows can connect
    /// meanwhile; stopping or handing back a relay afterwards still holds it.
    pub async fn poll_relay(&self) {
        let _one_at_a_time = self.polling.lock().await;
        let plan = self.state_machine.lock().await.begin_poll();
        let Some(plan) = plan else {
            return;
        };
        let polled = plan.run().await;
        let mut sm = self.state_machine.lock().await;
        let events = sm.finish_poll(polled).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
    }

    /// Show that Forager `version` is published.
    pub async fn set_update_available(&self, version: String) {
        let mut sm = self.state_machine.lock().await;
        let events = sm.set_update_available(version).await;
        if !events.is_empty() {
            self.publish(&sm, events);
        }
    }

    /// Take a snapshot and subscribe to changes after it, under the same lock.
    pub async fn observe(&self) -> (ForagerState, broadcast::Receiver<Event>) {
        let sm = self.state_machine.lock().await;
        (sm.current_state().clone(), self.events.subscribe())
    }
}

/// What the service works through. The default joins nothing through
/// hivectl and keeps settings in memory, as tests want.
#[derive(Default)]
pub struct ServiceOptions {
    /// The way to hivectl, for joining hives.
    pub hive: Option<Arc<dyn crate::hive::Hive>>,
    /// Where Forager's settings, consent records among them, are saved.
    pub settings_file: Option<PathBuf>,
}

impl ServiceOptions {
    /// Use the same hivectl path as the window and resolve it when commands run.
    pub fn production() -> Self {
        Self {
            hive: Some(Arc::new(HivectlClient::lazy(hivectl_path()))),
            settings_file: Some(settings_path()),
        }
    }
}

/// How often the service reads the relay's status.
const RELAY_POLL_INTERVAL: Duration = Duration::from_secs(15);

/// How often the service looks for a newer Forager release.
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Run `tick` every `period`, from now, until the service shuts down.
fn every<F, Fut>(period: Duration, mut shutdown: broadcast::Receiver<()>, mut tick: F)
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send,
{
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = interval.tick() => tick().await,
            }
        }
    });
}

/// The background service: owns the state and the socket windows connect to.
pub struct ForagerService {
    shared: Arc<Shared>,
    config: SocketConfig,
    shutdown_tx: broadcast::Sender<()>,
    listener: Mutex<Option<JoinHandle<Result<()>>>>,
}

impl ForagerService {
    /// Start the background service on the default socket, and look for a
    /// newer Forager release now and daily.
    pub async fn new() -> Result<Self> {
        let service = Self::start_with(
            SocketConfig::new(AuthToken::new())?,
            ServiceOptions::production(),
        )
        .await?;
        let shared = service.shared.clone();
        every(
            UPDATE_CHECK_INTERVAL,
            service.shutdown_tx.subscribe(),
            move || {
                let shared = shared.clone();
                async move {
                    match super::update_check::check().await {
                        Ok(Some(version)) => shared.set_update_available(version).await,
                        Ok(None) => {}
                        Err(e) => warn!("Cannot check for a newer Forager release: {}", e),
                    }
                }
            },
        );
        Ok(service)
    }

    /// Start the background service on `config`'s socket. Fails with
    /// [`socket::AlreadyRunning`], leaving the running service's socket and token
    /// alone, when another service owns it.
    pub async fn start(config: SocketConfig) -> Result<Self> {
        Self::start_with(config, ServiceOptions::default()).await
    }

    /// Start the background service on `config`'s socket, working through
    /// `options`.
    pub async fn start_with(config: SocketConfig, options: ServiceOptions) -> Result<Self> {
        let socket = ServiceSocket::new(config.clone()).await?;

        let (shutdown_tx, _) = broadcast::channel::<()>(16);
        let (events, _) = broadcast::channel(256);
        let mut machine =
            ServiceStateMachine::new(config.auth_token().clone(), shutdown_tx.clone());
        if let Some(hive) = options.hive {
            machine = machine.with_hive(hive);
        }
        if let Some(path) = options.settings_file {
            machine = machine.with_settings_file(path);
        }
        let shared = Arc::new(Shared {
            state_machine: Mutex::new(machine),
            events,
            joining: Mutex::new(()),
            starting: Mutex::new(()),
            polling: Mutex::new(()),
        });

        let supervised = shared.clone();
        every(RELAY_POLL_INTERVAL, shutdown_tx.subscribe(), move || {
            let shared = supervised.clone();
            async move { shared.poll_relay().await }
        });

        // A relay that outlived a previous service instance keeps taking
        // tasks with nobody supervising it; adopt it, so no relay Forager can find runs
        // unsupervised.
        let adopter = shared.clone();
        tokio::spawn(async move { adopter.adopt_orphaned_relay().await });

        // The listener task owns the socket outright: nothing else locks it.
        let listener = tokio::spawn(socket::run_listener(
            socket,
            shared.clone(),
            shutdown_tx.subscribe(),
        ));

        info!(
            "Forager service started on {}",
            config.socket_path().display()
        );

        Ok(Self {
            shared,
            config,
            shutdown_tx,
            listener: Mutex::new(Some(listener)),
        })
    }

    /// Subscribe to the events the service publishes.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.shared.events.subscribe()
    }

    /// Get the auth token for client connections.
    pub fn auth_token(&self) -> &AuthToken {
        self.config.auth_token()
    }

    /// Get the socket path for client connections.
    pub fn socket_path(&self) -> PathBuf {
        self.config.socket_path().clone()
    }

    /// Send a command to the service from inside its own process.
    pub async fn send_command(&self, cmd: ServiceCommand) -> Result<()> {
        match self.shared.handle(cmd).await {
            Event::Error { text, code } => Err(anyhow::anyhow!("{text} ({code})")),
            _ => Ok(()),
        }
    }

    /// Get current state.
    pub async fn get_state(&self) -> ForagerState {
        self.shared.current_state().await
    }

    /// Stop accepting clients, remove the socket and token, and release the
    /// socket for the next service.
    pub async fn shutdown(&self) -> Result<()> {
        self.shutdown_tx.send(()).ok();
        if let Some(listener) = self.listener.lock().await.take() {
            listener.await??;
        }
        Ok(())
    }

    /// The path a termination signal takes: stop the relay — hivectl hands
    /// the task it holds back first — then release the socket. A service
    /// killed by a signal without this leaves its relay running
    /// unsupervised, so neither the quota holds nor the isolation stops
    /// the poll enforces keep being enforced. A relay that cannot be
    /// stopped is reported, not fatal: the socket is still released.
    pub async fn shutdown_gracefully(&self) -> Result<()> {
        if let Err(e) = self
            .send_command(ServiceCommand::Quit { finish_first: false })
            .await
        {
            warn!("Cannot stop the relay before shutting down: {}", e);
        }
        self.shutdown().await
    }
}

/// Read the running service's state over its socket (window mode).
pub async fn get_service_state() -> Result<ForagerState, String> {
    ServiceClient::connect(&socket::default_dir())
        .await
        .map(|client| client.state().clone())
        .map_err(|e| e.to_string())
}

/// Send a command to the running service over its socket (window mode).
/// Returns the service's state after the command.
pub async fn send_command(cmd: Command) -> Result<ForagerState, String> {
    client::send_command_in(&socket::default_dir(), cmd)
        .await
        .map_err(|e| e.to_string())
}

/// Ensure the background service is running (window mode). The calling
/// executable must support starting the service with `--service`.
pub async fn ensure_service_running() -> Result<()> {
    static STARTUP: Mutex<()> = Mutex::const_new(());
    let _starting = STARTUP.lock().await;
    let config = SocketConfig::new(AuthToken::new())?;
    let socket_path = config.socket_path();

    if tokio::net::UnixStream::connect(socket_path).await.is_ok() {
        info!("Service already running");
        return Ok(());
    }

    info!("Starting background service");
    let exe = std::env::current_exe()?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("--service")
        .stdin(std::process::Stdio::null())
        // Not piped: nothing reads the pipes, and the service would die on its
        // first log line once they close.
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;

    for _ in 0..50 {
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        if tokio::net::UnixStream::connect(socket_path).await.is_ok() {
            info!("Service started successfully");
            return Ok(());
        }
    }

    Err(anyhow::anyhow!("Service failed to start within timeout"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{CheckResult, SetupPrerequisites};
    use tempfile::tempdir;
    use tokio::time::{Duration, timeout};

    /// Wait until the adoption a starting service runs in the background has
    /// finished. It holds the relay start back, so a join or start sent
    /// while it runs is answered "still starting" — which these tests, that
    /// send them right away, must not race with.
    async fn settle_startup_adoption(service: &ForagerService) {
        // Let the spawned adoption begin, then wait for it to let go.
        tokio::task::yield_now().await;
        drop(service.shared.starting.lock().await);
    }

    #[test]
    fn command_conversion() {
        let cmd = Command::Hello {
            version: 1,
            token: "test".into(),
        };
        let svc_cmd: ServiceCommand = cmd.into();
        assert!(matches!(svc_cmd, ServiceCommand::Hello { version: 1, .. }));
    }

    async fn start_in(dir: &std::path::Path) -> Result<ForagerService> {
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir, AuthToken::new()),
            ServiceOptions {
                hive: Some(Arc::new(crate::hive::fake::FakeHiveClient::new())),
                ..ServiceOptions::default()
            },
        )
        .await?;
        settle_startup_adoption(&service).await;
        Ok(service)
    }

    fn join(hive: &str) -> Command {
        Command::JoinHive {
            hub: "https://hub.example.com".into(),
            address: None,
            hive: hive.into(),
        }
    }

    /// A hive whose join takes `delay`, as a join over a slow network does.
    struct SlowJoin {
        inner: crate::hive::fake::FakeHiveClient,
        delay: std::time::Duration,
    }

    impl crate::hive::Hive for SlowJoin {
        fn capabilities(&self) -> Result<crate::state::Capabilities, crate::hive::HiveError> {
            self.inner.capabilities()
        }
        fn hubs_hives(
            &self,
            hub: &str,
        ) -> Result<Vec<crate::hive::HiveListing>, crate::hive::HiveError> {
            self.inner.hubs_hives(hub)
        }
        fn check_model(
            &self,
            hive: &str,
            tool: &str,
            model: &str,
            effort: &str,
        ) -> Result<crate::hive::Admission, crate::hive::HiveError> {
            self.inner.check_model(hive, tool, model, effort)
        }
        fn join(
            &self,
            hub: &str,
            hive: &str,
        ) -> Result<crate::state::HiveRef, crate::hive::HiveError> {
            std::thread::sleep(self.delay);
            self.inner.join(hub, hive)
        }
        fn joined_hives(&self) -> Result<Vec<crate::hive::JoinedHive>, crate::hive::HiveError> {
            self.inner.joined_hives()
        }
        fn hive_version(&self, hive: &str) -> Result<Option<String>, crate::hive::HiveError> {
            self.inner.hive_version(hive)
        }
        fn relay_start(&self, profile: &str, reserve: u8) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_start(profile, reserve)
        }
        fn relay_status(
            &self,
            name: &str,
        ) -> Result<crate::hive::RelayStatus, crate::hive::HiveError> {
            self.inner.relay_status(name)
        }
        fn relay_pause(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_pause(name)
        }
        fn relay_resume(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_resume(name)
        }
        fn relay_drain(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_drain(name)
        }
        fn relay_hand_back(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_hand_back(name)
        }
        fn relay_stop(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_stop(name)
        }
        fn github_sign_in(&self, token: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.github_sign_in(token)
        }
    }

    #[tokio::test]
    async fn a_slow_join_succeeds_and_does_not_block_other_windows() {
        let dir = tempdir().unwrap();
        let hive = SlowJoin {
            inner: crate::hive::fake::FakeHiveClient::new(),
            delay: std::time::Duration::from_secs(6),
        };
        let options = ServiceOptions {
            hive: Some(Arc::new(hive)),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;

        let path = dir.path().to_path_buf();
        let joining =
            tokio::spawn(async move { client::send_command_in(&path, join("test-hive")).await });

        // While hivectl runs, another window connects and is answered.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let other = timeout(Duration::from_secs(2), ServiceClient::connect(dir.path()))
            .await
            .expect("another window could not connect during a join")
            .unwrap();
        assert!(other.state().hive.is_none());

        // The join takes longer than an ordinary reply may, and still succeeds.
        let reply = joining
            .await
            .unwrap()
            .expect("the slow join was reported as failed");
        assert_eq!(
            reply.hive.map(|h| h.hive_name),
            Some("test-hive".to_string())
        );
        service.shutdown().await.unwrap();
    }

    /// A hive whose relay start path (the capabilities reads before it) takes
    /// `delay`, as launching the relay's container does.
    struct SlowStart {
        inner: crate::hive::fake::FakeHiveClient,
        delay: std::time::Duration,
    }

    impl crate::hive::Hive for SlowStart {
        fn capabilities(&self) -> Result<crate::state::Capabilities, crate::hive::HiveError> {
            std::thread::sleep(self.delay);
            self.inner.capabilities()
        }
        fn hubs_hives(
            &self,
            hub: &str,
        ) -> Result<Vec<crate::hive::HiveListing>, crate::hive::HiveError> {
            self.inner.hubs_hives(hub)
        }
        fn check_model(
            &self,
            hive: &str,
            tool: &str,
            model: &str,
            effort: &str,
        ) -> Result<crate::hive::Admission, crate::hive::HiveError> {
            self.inner.check_model(hive, tool, model, effort)
        }
        fn join(
            &self,
            hub: &str,
            hive: &str,
        ) -> Result<crate::state::HiveRef, crate::hive::HiveError> {
            self.inner.join(hub, hive)
        }
        fn joined_hives(&self) -> Result<Vec<crate::hive::JoinedHive>, crate::hive::HiveError> {
            self.inner.joined_hives()
        }
        fn hive_version(&self, hive: &str) -> Result<Option<String>, crate::hive::HiveError> {
            self.inner.hive_version(hive)
        }
        fn relay_start(&self, profile: &str, reserve: u8) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_start(profile, reserve)
        }
        fn relay_status(
            &self,
            name: &str,
        ) -> Result<crate::hive::RelayStatus, crate::hive::HiveError> {
            self.inner.relay_status(name)
        }
        fn relay_pause(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_pause(name)
        }
        fn relay_resume(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_resume(name)
        }
        fn relay_drain(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_drain(name)
        }
        fn relay_hand_back(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_hand_back(name)
        }
        fn relay_stop(&self, name: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.relay_stop(name)
        }
        fn github_sign_in(&self, token: &str) -> Result<(), crate::hive::HiveError> {
            self.inner.github_sign_in(token)
        }
    }

    #[tokio::test]
    async fn a_slow_relay_start_succeeds_and_does_not_block_other_windows() {
        let dir = tempdir().unwrap();
        let hive = SlowStart {
            inner: crate::hive::fake::FakeHiveClient::new(),
            delay: std::time::Duration::from_secs(6),
        };
        let options = ServiceOptions {
            hive: Some(Arc::new(hive)),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;

        // Joined, consenting and set up, so Start runs hivectl for a relay.
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            })
            .await;
        service
            .shared
            .handle(ServiceCommand::GiveConsent {
                hive: "test-hive".into(),
                tool: "claude".into(),
            })
            .await;

        let shared = service.shared.clone();
        let starting = tokio::spawn(async move { shared.handle(ServiceCommand::Start).await });

        // While hivectl runs, another window connects and is answered.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let other = timeout(Duration::from_secs(2), ServiceClient::connect(dir.path()))
            .await
            .expect("another window could not connect during a relay start")
            .unwrap();
        assert!(other.state().hive.is_some());

        // The start takes longer than an ordinary reply may, and still works.
        let reply = starting.await.unwrap();
        assert!(
            matches!(&reply, Event::Reply(state) if state.relay.is_some()),
            "unexpected reply: {reply:?}"
        );
        assert!(service.get_state().await.relay.is_some());
        service.shutdown().await.unwrap();
    }

    /// A service whose hive has joined, consented and started a relay, with
    /// the hive's status reads still quick. Set a delay on the returned
    /// fake to make the next relay poll slow.
    async fn service_with_relay(
        dir: &std::path::Path,
    ) -> (ForagerService, Arc<crate::hive::fake::FakeHiveClient>) {
        let hive = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let options = ServiceOptions {
            hive: Some(hive.clone()),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir, AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir,
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        for cmd in [
            ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            },
            ServiceCommand::GiveConsent {
                hive: "test-hive".into(),
                tool: "claude".into(),
            },
            ServiceCommand::Start,
        ] {
            service.shared.handle(cmd).await;
        }
        assert!(service.get_state().await.relay.is_some());
        (service, hive)
    }

    #[tokio::test]
    async fn a_slow_relay_poll_does_not_block_other_windows() {
        let dir = tempdir().unwrap();
        let (service, hive) = service_with_relay(dir.path()).await;

        hive.set_delay("relay_status", Duration::from_secs(6));
        let shared = service.shared.clone();
        let polling = tokio::spawn(async move { shared.poll_relay().await });

        // While hivectl runs, another window connects and is answered.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let other = timeout(Duration::from_secs(2), ServiceClient::connect(dir.path()))
            .await
            .expect("another window could not connect during a relay poll")
            .unwrap();
        assert!(other.state().relay.is_some());

        polling.await.unwrap();
        // The poll gave the relay back: commands that use it still work.
        assert!(service.get_state().await.relay.is_some());
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn joining_another_hive_during_a_poll_still_stops_the_old_relay() {
        let dir = tempdir().unwrap();
        let (service, hive) = service_with_relay(dir.path()).await;

        hive.set_delay("relay_status", Duration::from_secs(2));
        let shared = service.shared.clone();
        let polling = tokio::spawn(async move { shared.poll_relay().await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "other-hive".into(),
            })
            .await;
        polling.await.unwrap();

        let state = service.get_state().await;
        assert_eq!(
            state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("other-hive")
        );
        assert!(
            state
                .relay
                .as_ref()
                .is_none_or(|r| r.status == crate::state::RelayStatus::Stopped),
            "the old hive's relay outlived the switch"
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_cancelled_start_request_still_records_the_relay() {
        let dir = tempdir().unwrap();
        let hive = SlowStart {
            inner: crate::hive::fake::FakeHiveClient::new(),
            delay: Duration::from_millis(500),
        };
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(Arc::new(hive)),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            })
            .await;
        service
            .shared
            .handle(ServiceCommand::GiveConsent {
                hive: "test-hive".into(),
                tool: "claude".into(),
            })
            .await;

        let shared = service.shared.clone();
        let starting = tokio::spawn(async move { shared.handle(ServiceCommand::Start).await });
        timeout(Duration::from_secs(2), async {
            loop {
                let refusal = service
                    .shared
                    .state_machine
                    .lock()
                    .await
                    .join_refusal("test-hive");
                if matches!(refusal, Some(Event::Error { code, .. }) if code == "START_IN_PROGRESS") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("relay start did not begin");
        starting.abort();
        assert!(starting.await.unwrap_err().is_cancelled());
        timeout(Duration::from_secs(3), async {
            while service.get_state().await.relay.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("cancelled request left the relay start unrecorded");
        assert!(
            service
                .shared
                .state_machine
                .lock()
                .await
                .join_refusal("test-hive")
                .is_none()
        );
        service.shutdown().await.unwrap();
    }

    fn passed_checks() -> SetupPrerequisites {
        SetupPrerequisites {
            container_runtime: CheckResult::Ok,
            hivectl: CheckResult::Ok,
            github_signin: CheckResult::Ok,
            claude_signin: CheckResult::Ok,
        }
    }

    #[tokio::test]
    async fn a_restarted_service_adopts_the_relay_that_outlived_it() {
        let dir = tempdir().unwrap();
        let fake = Arc::new(crate::hive::fake::FakeHiveClient::new());
        let options = ServiceOptions {
            hive: Some(fake.clone()),
            settings_file: None,
        };
        let service =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        for cmd in [
            ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            },
            ServiceCommand::GiveConsent {
                hive: "test-hive".into(),
                tool: "claude".into(),
            },
            ServiceCommand::Start,
        ] {
            service.shared.handle(cmd).await;
        }
        assert!(service.get_state().await.relay.is_some());
        service.shutdown().await.unwrap();

        // The service is gone; the relay it started keeps running under
        // hivectl's detached supervisor, taking tasks with nobody
        // supervising it.
        assert!(fake.is_relay_started());
        assert!(
            crate::hive::Hive::joined_hives(fake.as_ref())
                .unwrap()
                .iter()
                .any(|j| !j.relays.is_empty())
        );

        // A new service instance adopts it instead of showing an empty
        // state, and starts no second relay beside it.
        let dir = tempdir().unwrap();
        let options = ServiceOptions {
            hive: Some(fake.clone()),
            settings_file: None,
        };
        let restarted =
            ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
                .await
                .unwrap();
        settle_startup_adoption(&restarted).await;
        timeout(Duration::from_secs(5), async {
            while restarted.get_state().await.relay.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the running relay was not adopted");
        let state = restarted.get_state().await;
        assert_eq!(
            state.relay.as_ref().map(|r| r.isolation.as_str()),
            Some("podman")
        );
        assert_eq!(fake.relay_start_calls(), 1, "a second relay was started");
        restarted.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn window_setup_allows_start_to_reach_the_relay() {
        use crate::hive::fake::FakeHiveClient;

        let dir = tempdir().unwrap();
        let hive = Arc::new(FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(hive.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;

        client::send_command_in(dir.path(), join("test-hive"))
            .await
            .unwrap();
        let ready = Command::UpdateSetup {
            checks: passed_checks(),
        };
        let state = client::send_command_in(dir.path(), ready.clone())
            .await
            .unwrap();
        assert_eq!(state.setup.prerequisites, passed_checks());

        let error = client::send_command_in(dir.path(), Command::Start)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("CONSENT_NEEDED"));
        assert!(!hive.is_relay_started());

        client::send_command_in(
            dir.path(),
            Command::GiveConsent {
                hive: "test-hive".into(),
                tool: crate::join::DEFAULT_TOOL.into(),
            },
        )
        .await
        .unwrap();
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: SetupPrerequisites {
                    claude_signin: CheckResult::Missing {
                        fix: "Sign in again.".into(),
                    },
                    ..passed_checks()
                },
            },
        )
        .await
        .unwrap();

        let error = client::send_command_in(dir.path(), Command::Start)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Claude Code sign-in: Sign in again. (SETUP_INCOMPLETE)"
        );
        assert!(!hive.is_relay_started());

        let state = client::send_command_in(dir.path(), ready).await.unwrap();
        assert_eq!(state.setup.consent, CheckResult::Ok);
        let started = client::send_command_in(dir.path(), Command::Start)
            .await
            .unwrap();
        assert!(started.relay.is_some());
        assert!(hive.is_relay_started());
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_signal_shutdown_stops_the_relay_and_releases_the_socket() {
        use crate::hive::fake::FakeHiveClient;

        let dir = tempdir().unwrap();
        let hive = Arc::new(FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(hive.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;

        client::send_command_in(dir.path(), join("test-hive"))
            .await
            .unwrap();
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        client::send_command_in(
            dir.path(),
            Command::GiveConsent {
                hive: "test-hive".into(),
                tool: crate::join::DEFAULT_TOOL.into(),
            },
        )
        .await
        .unwrap();
        client::send_command_in(dir.path(), Command::Start)
            .await
            .unwrap();
        assert!(hive.is_relay_started());

        // A termination signal (SIGINT or SIGTERM) must not kill the
        // service with the relay still running: the relay is stopped —
        // hivectl hands the task it holds back first — before the socket
        // is released.
        service.shutdown_gracefully().await.unwrap();

        assert_eq!(hive.get_relay_status().status, "stopped");
        assert!(!dir.path().join("socket").exists());
    }

    #[tokio::test]
    async fn window_command_changes_the_running_service() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        // Sent the way the window's commands send it.
        let reply = client::send_command_in(dir.path(), join("bees"))
            .await
            .unwrap();

        assert_eq!(
            reply.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("bees")
        );
        let state = service.get_state().await;
        assert_eq!(
            state.hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("bees")
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn reopened_window_sees_the_current_state() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        let first = ServiceClient::connect(dir.path()).await.unwrap();
        first.send(join("bees")).await.unwrap();

        let reopened = ServiceClient::connect(dir.path()).await.unwrap();
        assert_eq!(
            reopened.state().hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("bees")
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn changes_reach_every_connected_window() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        let mut watcher = ServiceClient::connect(dir.path()).await.unwrap();
        let sender = ServiceClient::connect(dir.path()).await.unwrap();
        sender.send(join("bees")).await.unwrap();

        let event = timeout(Duration::from_secs(5), watcher.next_event())
            .await
            .expect("no event reached the other window")
            .unwrap();
        match event {
            Some(Event::State(state)) => {
                assert_eq!(state.hive.map(|h| h.hive_name), Some("bees".to_string()))
            }
            other => panic!("expected a state event, got {other:?}"),
        }
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn second_service_leaves_the_first_alone() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();
        let client = ServiceClient::connect(dir.path()).await.unwrap();

        let second = start_in(dir.path()).await;
        let err = second.err().expect("a second service started");
        assert!(
            err.is::<socket::AlreadyRunning>(),
            "unexpected error: {err}"
        );

        // The first service's token and socket are untouched.
        let token = tokio::fs::read_to_string(dir.path().join("token"))
            .await
            .unwrap();
        assert_eq!(token, service.auth_token().to_string());
        let reply = client.send(join("bees")).await.unwrap();
        assert!(reply.hive.is_some());
        let fresh = ServiceClient::connect(dir.path()).await.unwrap();
        assert!(fresh.state().hive.is_some());
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn service_can_start_again_after_shutdown() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();
        service.shutdown().await.unwrap();
        assert!(!dir.path().join("socket").exists());
        assert!(!dir.path().join("token").exists());

        let again = start_in(dir.path()).await.unwrap();
        ServiceClient::connect(dir.path()).await.unwrap();
        again.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn window_without_a_service_gets_an_error() {
        let dir = tempdir().unwrap();
        assert!(ServiceClient::connect(dir.path()).await.is_err());
    }

    #[tokio::test]
    async fn observers_see_the_state_a_failed_command_leaves() {
        use crate::hive::fake::FakeHiveClient;
        let dir = tempdir().unwrap();
        let fake = Arc::new(FakeHiveClient::new());
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(fake.clone()),
                settings_file: None,
            },
        )
        .await
        .unwrap();
        settle_startup_adoption(&service).await;
        client::send_command_in(
            dir.path(),
            Command::UpdateSetup {
                checks: passed_checks(),
            },
        )
        .await
        .unwrap();
        service
            .shared
            .handle(ServiceCommand::JoinHive {
                hub: "https://hub.example.com".into(),
                address: None,
                hive: "test-hive".into(),
            })
            .await;
        service
            .shared
            .handle(ServiceCommand::GiveConsent {
                hive: "test-hive".into(),
                tool: "claude".into(),
            })
            .await;
        service.shared.handle(ServiceCommand::Start).await;
        fake.set_fail(
            "relay_drain",
            crate::hive::HiveError::Other("hivectl refused".into()),
        );

        let mut events = service.subscribe();
        let reply = service
            .shared
            .handle(ServiceCommand::SetNoNewTasks { enabled: true })
            .await;
        assert!(
            matches!(&reply, Event::Error { code, .. } if code == "RELAY_DRAIN_FAILED"),
            "{reply:?}"
        );
        let mut last = None;
        while let Ok(event) = events.try_recv() {
            if let Event::State(state) = event {
                last = Some(state.mode);
            }
        }
        assert_eq!(last, Some(crate::state::Mode::NeedsAttention));
        assert_eq!(
            service.get_state().await.mode,
            crate::state::Mode::NeedsAttention
        );
        service.shutdown().await.unwrap();
    }
}
