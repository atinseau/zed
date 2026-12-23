//! An SSH transport that runs inside the Zed process, built on [`russh`].
//!
//! iOS apps cannot start processes, so Zed cannot run the `ssh` binary there, and connects to
//! SSH hosts with this transport instead. It sets up the host and starts the proxy of the remote
//! server with the same commands as [`super::ssh`], which it runs on SSH channels, and uploads
//! files with SFTP.
//!
//! Like `ssh`, it reads the destination, the port, the user and the identity files from
//! [`SshConnectionOptions`] and the `ssh` arguments that they hold, uses the default identity
//! files of `~/.ssh` when the arguments name none, and asks the user to confirm the key of a host
//! that its `known_hosts` file does not list yet. It does not read `~/.ssh/config`, and has no
//! SSH agent.
#![cfg_attr(
    not(target_os = "ios"),
    allow(
        dead_code,
        reason = "only iOS connects with this transport, other platforms build it for its tests"
    )
)]

use crate::{
    RemoteClientDelegate, RemoteOs, SshConnectionOptions, SshPortForwardOption,
    command::RemoteCommand,
    remote_client::{CommandTemplate, RemoteConnection, RemoteConnectionOptions, RemotePty},
    transport::ssh::{
        RemoteServerInstaller, SshHost, SshSession, parse_port_forward_spec, proxy_command,
        remote_command, staged_launcher_exec,
    },
};
use ::russh::{
    ChannelMsg, Disconnect, MethodKind, MethodSet, Sig,
    client::{self, AuthResult, KeyboardInteractiveAuthResponse},
    keys::{
        self, Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey,
        PublicKeyOrCertificate, known_hosts,
    },
};
use anyhow::{Context as _, Result, anyhow, bail};
use askpass::IKnowWhatIAmDoingAndIHaveReadTheDocs;
use async_trait::async_trait;
use collections::HashMap;
use futures::{
    FutureExt as _, StreamExt as _, TryStreamExt as _,
    channel::{
        mpsc::{self, Sender, UnboundedReceiver, UnboundedSender},
        oneshot,
    },
    select_biased,
};
use gpui::{App, AppContext as _, AsyncApp, Task};
use parking_lot::Mutex;
use release_channel::{AppVersion, ReleaseChannel};
use rpc::proto::Envelope;
use russh_sftp::client::SftpSession;
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncWriteExt as _, BufReader};
use tokio_util::compat::TokioAsyncWriteCompatExt as _;
use util::{
    paths::{PathStyle, RemotePathBuf},
    rel_path::RelPath,
    shell::ShellKind,
};

/// The identity files that `ssh` tries when no argument names one, among those that this
/// transport can use.
const DEFAULT_IDENTITY_FILES: [&str; 3] = ["id_rsa", "id_ecdsa", "id_ed25519"];

/// How long to wait for the host to accept the TCP connection without a `ConnectTimeout`,
/// like the `ssh` transport waits for a connection that opens no prompt.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(17);

/// How long to wait for the host to answer an SFTP request. The `sftp` command has no such
/// limit. The default of `russh-sftp`, 10 seconds, fails uploads that TCP would resume after
/// a phone changes networks or a VPN changes routes.
const SFTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// How many times to ask for a password or a passphrase, like `NumberOfPasswordPrompts`.
const PROMPT_ATTEMPTS: usize = 3;

const NO_SSH_PROCESS: &str = "Zed connects to this SSH host without an ssh process, \
    and cannot run this command on the host through one";

pub(crate) struct RusshRemoteConnection {
    session: Arc<RusshSession>,
    host: SshHost,
    remote_binary_path: Option<Arc<RelPath>>,
    killed: AtomicBool,
    port_forwards: Mutex<Vec<AbortOnDrop>>,
}

impl RusshRemoteConnection {
    pub(crate) async fn new(
        connection_options: SshConnectionOptions,
        known_os: Option<RemoteOs>,
        delegate: Arc<dyn RemoteClientDelegate>,
        cx: &mut AsyncApp,
    ) -> Result<Self> {
        Self::connect(
            connection_options,
            known_os,
            delegate,
            &LocalEnvironment::current(),
            cx,
        )
        .await
    }

    async fn connect(
        connection_options: SshConnectionOptions,
        known_os: Option<RemoteOs>,
        delegate: Arc<dyn RemoteClientDelegate>,
        local: &LocalEnvironment,
        cx: &mut AsyncApp,
    ) -> Result<Self> {
        let destination = Destination::new(&connection_options, local)?;
        delegate.set_status(Some("Connecting"), cx);
        let session = Arc::new(
            RusshSession::connect(connection_options, &destination, local, &delegate, cx)
                .await
                .context("Failed to connect to host")?,
        );
        let port_forwards = destination
            .port_forwards
            .iter()
            .map(|forward| forward_port(&session, forward.clone()))
            .collect();
        let host = session.probe_host(known_os).await?;

        let (release_channel, version) =
            cx.update(|cx| (ReleaseChannel::global(cx), AppVersion::global(cx)));
        let remote_binary_path = RemoteServerInstaller {
            session: session.as_ref(),
            platform: host.platform,
            shell_kind: host.shell_kind,
        }
        .ensure_server_binary(&delegate, release_channel, version, cx)
        .await?;

        Ok(Self {
            session,
            host,
            remote_binary_path: Some(remote_binary_path),
            killed: AtomicBool::new(false),
            port_forwards: Mutex::new(port_forwards),
        })
    }
}

#[async_trait(?Send)]
impl RemoteConnection for RusshRemoteConnection {
    fn start_proxy(
        &self,
        unique_identifier: String,
        reconnect: bool,
        incoming_tx: UnboundedSender<Envelope>,
        outgoing_rx: UnboundedReceiver<Envelope>,
        connection_activity_tx: Sender<()>,
        delegate: Arc<dyn RemoteClientDelegate>,
        cx: &mut AsyncApp,
    ) -> Task<Result<i32>> {
        delegate.set_status(Some("Starting proxy"), cx);

        let Some(remote_binary_path) = self.remote_binary_path.clone() else {
            return Task::ready(Err(anyhow!("Remote binary path not set")));
        };
        let (program, args) = proxy_command(
            self.host.platform.os,
            &remote_binary_path.display(self.host.path_style),
            unique_identifier,
            reconnect,
        );
        let command = remote_command(self.host.shell_kind, &program, &args);
        let session = self.session.clone();
        cx.spawn(async move |cx| {
            let channel = session
                .handle
                .channel_open_session()
                .await
                .context("opening an SSH channel for the remote server")?;
            channel.exec(true, command).await?;
            let (mut reader, writer) = channel.split();
            let stdin = Box::pin(writer.make_writer()).compat_write();
            let (stdout_tx, stdout_rx) = mpsc::unbounded::<std::io::Result<Vec<u8>>>();
            let (stderr_tx, stderr_rx) = mpsc::unbounded::<std::io::Result<Vec<u8>>>();
            // Splits the messages of the channel into the standard streams of the proxy, until
            // the channel closes.
            let channel_task = cx.background_spawn(async move {
                let mut status = None;
                while let Some(message) = reader.wait().await {
                    match message {
                        ChannelMsg::Data { data } => {
                            stdout_tx.unbounded_send(Ok(data.to_vec())).ok();
                        }
                        ChannelMsg::ExtendedData { data, ext: 1 } => {
                            stderr_tx.unbounded_send(Ok(data.to_vec())).ok();
                        }
                        ChannelMsg::ExitStatus { exit_status } => {
                            status = Some(exit_status as i32);
                        }
                        ChannelMsg::ExitSignal { signal_name, .. } => {
                            log::error!("remote server proxy killed by signal {signal_name:?}");
                            status = Some(1);
                        }
                        ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                status
            });
            let exit_status = async move {
                channel_task
                    .await
                    .context("the SSH connection to the remote server closed")
            };
            super::handle_rpc_messages_over_stdio(
                stdin,
                stdout_rx.into_async_read(),
                stderr_rx.into_async_read(),
                exit_status,
                incoming_tx,
                outgoing_rx,
                connection_activity_tx,
                cx,
            )
            .await
        })
    }

    fn upload_directory(
        &self,
        src_path: PathBuf,
        dest_path: RemotePathBuf,
        cx: &App,
    ) -> Task<Result<()>> {
        let session = self.session.clone();
        cx.background_spawn(async move {
            let sftp = session.sftp().await?;
            spawn_on_tokio(&session.runtime, async move {
                let mut pending = vec![(src_path, dest_path.to_string())];
                while let Some((local_directory, remote_directory)) = pending.pop() {
                    sftp.create_dir(remote_directory.clone())
                        .await
                        .with_context(|| format!("creating {remote_directory} on the host"))?;
                    let mut entries = tokio::fs::read_dir(&local_directory)
                        .await
                        .with_context(|| format!("failed to read {local_directory:?}"))?;
                    while let Some(entry) = entries.next_entry().await? {
                        let remote_path =
                            format!("{remote_directory}/{}", entry.file_name().to_string_lossy());
                        if entry.file_type().await?.is_dir() {
                            pending.push((entry.path(), remote_path));
                        } else {
                            upload_file(&sftp, &entry.path(), remote_path).await?;
                        }
                    }
                }
                anyhow::Ok(())
            })
            .await?
        })
    }

    async fn kill(&self) -> Result<()> {
        self.killed.store(true, Ordering::Release);
        self.port_forwards.lock().clear();
        if let Err(error) = self
            .session
            .handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await
        {
            log::debug!("SSH session already closed: {error}");
        }
        Ok(())
    }

    fn has_been_killed(&self) -> bool {
        self.killed.load(Ordering::Acquire) || self.session.handle.is_closed()
    }

    fn build_command(
        &self,
        _program: Option<String>,
        _args: &[String],
        _env: &HashMap<String, String>,
        _working_dir: Option<String>,
        _port_forward: Option<(u16, String, u16)>,
        _interactive: crate::Interactive,
    ) -> Result<CommandTemplate> {
        Err(anyhow!(NO_SSH_PROCESS))
    }

    fn build_stdio_command(&self, _command: RemoteCommand) -> Result<(CommandTemplate, Vec<u8>)> {
        Err(anyhow!(NO_SSH_PROCESS))
    }

    fn build_staged_command(
        &self,
        _working_dir: Option<String>,
        _socket_path: &str,
        _token: &str,
        _interactive: crate::Interactive,
    ) -> Result<CommandTemplate> {
        Err(anyhow!(NO_SSH_PROCESS))
    }

    fn start_staged_pty(
        &self,
        working_dir: Option<String>,
        socket_path: &str,
        token: &str,
        cx: &mut AsyncApp,
    ) -> Option<Task<Result<RemotePty>>> {
        let command = self
            .remote_binary_path
            .as_ref()
            .context("Remote binary path not set")
            .and_then(|remote_binary_path| {
                staged_launcher_exec(
                    working_dir,
                    self.host.path_style,
                    self.host.shell_kind,
                    self.host.home_dir.as_deref(),
                    remote_binary_path,
                    socket_path,
                    token,
                )
            });
        let session = self.session.clone();
        Some(cx.background_spawn(async move { session.start_pty(command?).await }))
    }

    fn build_forward_ports_command(
        &self,
        _forwards: Vec<(u16, String, u16)>,
    ) -> Result<CommandTemplate> {
        Err(anyhow!(NO_SSH_PROCESS))
    }

    fn connection_options(&self) -> RemoteConnectionOptions {
        RemoteConnectionOptions::Ssh(self.session.options.clone())
    }

    fn path_style(&self) -> PathStyle {
        self.host.path_style
    }

    fn remote_platform(&self) -> crate::RemotePlatform {
        self.host.platform
    }

    fn remote_os_version(&self) -> Option<String> {
        self.host.os_version.clone()
    }

    fn shell(&self) -> String {
        self.host.shell.clone()
    }

    fn default_system_shell(&self) -> String {
        self.host.default_system_shell.clone()
    }

    fn has_wsl_interop(&self) -> bool {
        false
    }
}

/// The local files and user that a connection depends on.
struct LocalEnvironment {
    home_dir: PathBuf,
    known_hosts_file: PathBuf,
    user: Option<String>,
}

impl LocalEnvironment {
    fn current() -> Self {
        Self {
            home_dir: paths::home_dir().clone(),
            known_hosts_file: paths::data_dir().join("ssh").join("known_hosts"),
            user: std::env::var("USER")
                .or_else(|_| std::env::var("LOGNAME"))
                .ok()
                .filter(|user| !user.is_empty()),
        }
    }

    /// Shows a local path relative to the home directory, which is the long path of the app
    /// container on iOS.
    fn display_path(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home_dir) {
            Ok(relative) => Path::new("~").join(relative).display().to_string(),
            Err(_) => path.display().to_string(),
        }
    }
}

/// Where and as whom to connect, from [`SshConnectionOptions`] and the `ssh` arguments that it
/// holds.
#[derive(Debug, PartialEq)]
struct Destination {
    host: String,
    port: u16,
    user: String,
    identity_files: Vec<PathBuf>,
    known_hosts_file: PathBuf,
    connect_timeout: Duration,
    port_forwards: Vec<SshPortForwardOption>,
}

impl Destination {
    /// Reads the options like `ssh`. The fields of the options come first, then the first
    /// value of each argument. Paths are relative to the home directory.
    fn new(options: &SshConnectionOptions, local: &LocalEnvironment) -> Result<Self> {
        let mut host = None;
        let mut port = None;
        let mut user = None;
        let mut identity_files = Vec::new();
        let mut known_hosts_file = None;
        let mut connect_timeout = options
            .connection_timeout
            .map(|seconds| Duration::from_secs(seconds.into()));
        let mut port_forwards = options.port_forwards.clone().unwrap_or_default();
        let expand_path = |path: &str| {
            let path = path
                .strip_prefix('~')
                .map_or(path, |rest| rest.strip_prefix('/').unwrap_or(rest));
            local.home_dir.join(path)
        };

        let mut args = options.args.iter().flatten();
        while let Some(arg) = args.next() {
            let mut chars = arg.chars();
            let (Some('-'), Some(flag)) = (chars.next(), chars.next()) else {
                bail!("unsupported ssh argument {arg:?}");
            };
            let inline_value = chars.as_str();
            let mut value = || -> Result<String> {
                if inline_value.is_empty() {
                    args.next()
                        .cloned()
                        .with_context(|| format!("missing value for ssh argument {arg}"))
                } else {
                    Ok(inline_value.to_owned())
                }
            };
            match flag {
                'i' => identity_files.push(expand_path(&value()?)),
                'p' => {
                    let value = value()?;
                    port.get_or_insert(parse_port(&value)?);
                }
                'l' => {
                    user.get_or_insert(value()?);
                }
                'L' => port_forwards.push(parse_port_forward_spec(&value()?)?),
                'J' => bail!(unsupported_option("ProxyJump")),
                'o' => {
                    let option = value()?;
                    let (key, value) = option
                        .split_once(|c: char| c == '=' || c.is_whitespace())
                        .map(|(key, value)| {
                            (key, value.trim_start_matches(['=', ' ', '\t']).trim())
                        })
                        .unwrap_or((option.as_str(), ""));
                    match key.to_ascii_lowercase().as_str() {
                        "hostname" => {
                            host.get_or_insert(value.to_owned());
                        }
                        "port" => {
                            port.get_or_insert(parse_port(value)?);
                        }
                        "user" => {
                            user.get_or_insert(value.to_owned());
                        }
                        "identityfile" => identity_files.push(expand_path(value)),
                        "userknownhostsfile" => {
                            if let Some(path) = value.split_whitespace().next() {
                                known_hosts_file.get_or_insert_with(|| expand_path(path));
                            }
                        }
                        "connecttimeout" => {
                            let seconds = value.parse().with_context(|| {
                                format!("invalid ConnectTimeout value {value:?}")
                            })?;
                            connect_timeout.get_or_insert(Duration::from_secs(seconds));
                        }
                        "localforward" => {
                            let spec = value.replacen(char::is_whitespace, ":", 1);
                            port_forwards.push(parse_port_forward_spec(&spec)?);
                        }
                        "proxycommand" | "proxyjump" if !value.eq_ignore_ascii_case("none") => {
                            bail!(unsupported_option(key))
                        }
                        _ => log::warn!("ignoring the ssh option {option:?}"),
                    }
                }
                'B' | 'b' | 'c' | 'D' | 'E' | 'e' | 'F' | 'I' | 'm' | 'O' | 'P' | 'Q' | 'R'
                | 'S' | 'W' | 'w' => {
                    let value = value()?;
                    log::warn!("ignoring the ssh argument {arg} {value}");
                }
                _ => log::warn!("ignoring the ssh argument {arg}"),
            }
        }

        let host = host.unwrap_or_else(|| options.host.to_string());
        let user = options
            .username
            .clone()
            .or(user)
            .or_else(|| local.user.clone())
            .with_context(|| {
                format!("No user name for {host}. Add one to the connection, as in user@{host}.")
            })?;
        if identity_files.is_empty() {
            identity_files = DEFAULT_IDENTITY_FILES
                .iter()
                .map(|name| local.home_dir.join(".ssh").join(name))
                .collect();
        }
        Ok(Self {
            host,
            port: options.port.or(port).unwrap_or(22),
            user,
            identity_files,
            known_hosts_file: known_hosts_file.unwrap_or_else(|| local.known_hosts_file.clone()),
            connect_timeout: connect_timeout.unwrap_or(DEFAULT_CONNECT_TIMEOUT),
            port_forwards,
        })
    }
}

fn parse_port(value: &str) -> Result<u16> {
    value
        .parse()
        .with_context(|| format!("invalid port {value:?}"))
}

fn unsupported_option(option: &str) -> String {
    format!(
        "Zed connects to this SSH host without an ssh process, and does not support the {option} option"
    )
}

/// The name of a host in `known_hosts` and in the messages of `ssh`.
fn known_host_name(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    }
}

/// The name of a key type in the messages of `ssh`.
fn key_type_name(key: &PublicKey) -> String {
    match key.algorithm() {
        Algorithm::Ed25519 => "ED25519".to_owned(),
        Algorithm::Ecdsa { .. } => "ECDSA".to_owned(),
        Algorithm::Rsa { .. } => "RSA".to_owned(),
        Algorithm::Dsa => "DSA".to_owned(),
        algorithm => algorithm.as_str().to_ascii_uppercase(),
    }
}

/// The question that `ssh` asks about a host key missing from `known_hosts`.
fn unknown_host_key_prompt(host: &str, port: u16, address: SocketAddr, key: &PublicKey) -> String {
    format!(
        "The authenticity of host '{} ({})' can't be established.\n\
         {} key fingerprint is {}.\n\
         This key is not known by any other names.\n\
         Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        known_host_name(host, port),
        known_host_name(&address.ip().to_string(), port),
        key_type_name(key),
        key.fingerprint(HashAlg::Sha256),
    )
}

/// The error of `ssh` for a host key that differs from the one in `known_hosts`.
fn changed_host_key_message(
    host: &str,
    port: u16,
    key: &PublicKey,
    known_hosts_file: &str,
    line: usize,
) -> String {
    format!(
        "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\n\
         IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\n\
         Someone could be eavesdropping on you right now (man-in-the-middle attack)!\n\
         It is also possible that a host key has just been changed.\n\
         The fingerprint for the {} key sent by the remote host {} is\n\
         {}.\n\
         Offending {} key in {known_hosts_file}:{line}\n\
         Host key verification failed.",
        key_type_name(key),
        known_host_name(host, port),
        key.fingerprint(HashAlg::Sha256),
        key_type_name(key),
    )
}

/// Asks the user through the prompt of the delegate, as `ssh` does through askpass.
async fn ask(
    delegate: &Arc<dyn RemoteClientDelegate>,
    prompt: String,
    cx: &mut AsyncApp,
) -> Result<String> {
    let (answer_tx, answer_rx) = oneshot::channel();
    let (_cancel_tx, cancel_rx) = oneshot::channel();
    delegate.ask_password(prompt, answer_tx, cancel_rx, cx);
    answer_rx
        .await
        .context("SSH connection canceled")?
        .decrypt(IKnowWhatIAmDoingAndIHaveReadTheDocs)
}

/// A question that the handshake asks the user.
struct Prompt {
    text: String,
    answer: oneshot::Sender<String>,
}

struct ClientHandler {
    host: String,
    port: u16,
    address: SocketAddr,
    known_hosts_file: PathBuf,
    known_hosts_file_display: String,
    prompts: UnboundedSender<Prompt>,
}

impl client::Handler for ClientHandler {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, server_key: &PublicKeyOrCertificate) -> Result<bool> {
        let key = match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(certificate) => {
                PublicKey::from(certificate.public_key().clone())
            }
        };
        match known_hosts::check_known_hosts_path(
            &self.host,
            self.port,
            &key,
            &self.known_hosts_file,
        ) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(keys::Error::KeyChanged { line }) => bail!(changed_host_key_message(
                &self.host,
                self.port,
                &key,
                &self.known_hosts_file_display,
                line,
            )),
            Err(error) => {
                return Err(anyhow::Error::new(error)
                    .context(format!("reading {}", self.known_hosts_file_display)));
            }
        }

        let prompt = unknown_host_key_prompt(&self.host, self.port, self.address, &key);
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let mut accepted = false;
        for _ in 0..PROMPT_ATTEMPTS {
            let (answer_tx, answer_rx) = oneshot::channel();
            self.prompts.unbounded_send(Prompt {
                text: prompt.clone(),
                answer: answer_tx,
            })?;
            let answer = answer_rx.await.context("SSH connection canceled")?;
            let answer = answer.trim();
            if answer.eq_ignore_ascii_case("yes") || answer == fingerprint {
                accepted = true;
                break;
            } else if answer.eq_ignore_ascii_case("no") {
                break;
            }
        }
        anyhow::ensure!(accepted, "Host key verification failed.");

        known_hosts::learn_known_hosts_path(&self.host, self.port, &key, &self.known_hosts_file)
            .with_context(|| format!("adding the host key to {}", self.known_hosts_file_display))?;
        log::info!(
            "Permanently added '{}' ({}) to the list of known hosts.",
            known_host_name(&self.host, self.port),
            key_type_name(&key),
        );
        Ok(true)
    }
}

/// An authenticated SSH session, which runs on the Tokio runtime of Zed.
struct RusshSession {
    options: SshConnectionOptions,
    handle: client::Handle<ClientHandler>,
    runtime: tokio::runtime::Handle,
}

impl RusshSession {
    async fn connect(
        options: SshConnectionOptions,
        destination: &Destination,
        local: &LocalEnvironment,
        delegate: &Arc<dyn RemoteClientDelegate>,
        cx: &mut AsyncApp,
    ) -> Result<Self> {
        let runtime = cx.update(|cx| gpui_tokio::Tokio::handle(cx));
        let (prompts_tx, mut prompts_rx) = mpsc::unbounded::<Prompt>();
        let host = destination.host.clone();
        let port = destination.port;
        let connect_timeout = destination.connect_timeout;
        let known_hosts_file = destination.known_hosts_file.clone();
        let known_hosts_file_display = local.display_path(&known_hosts_file);
        let mut connecting = pin!(
            spawn_on_tokio(&runtime, async move {
                let stream = tokio::time::timeout(
                    connect_timeout,
                    tokio::net::TcpStream::connect((host.as_str(), port)),
                )
                .await
                .map_err(|_| anyhow!("connecting to host timed out"))?
                .with_context(|| format!("connecting to {host} port {port}"))?;
                let address = stream.peer_addr()?;
                let config = client::Config {
                    nodelay: true,
                    ..Default::default()
                };
                let handler = ClientHandler {
                    host,
                    port,
                    address,
                    known_hosts_file,
                    known_hosts_file_display,
                    prompts: prompts_tx,
                };
                client::connect_stream(Arc::new(config), stream, handler).await
            })
            .fuse()
        );
        let mut handle = loop {
            select_biased! {
                handle = connecting => break handle??,
                prompt = prompts_rx.next() => match prompt {
                    Some(prompt) => {
                        let answer = ask(delegate, prompt.text, cx).await?;
                        prompt.answer.send(answer).ok();
                    }
                    None => break connecting.await??,
                },
            }
        };

        authenticate(&mut handle, destination, local, delegate, cx).await?;
        Ok(Self {
            options,
            handle,
            runtime,
        })
    }

    async fn exec(&self, command: &str, input: &[u8]) -> Result<CommandOutput> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("opening an SSH channel")?;
        channel.exec(true, command).await?;
        let (mut reader, writer) = channel.split();
        let write = async {
            if !input.is_empty() {
                writer.data_bytes(input.to_vec()).await?;
            }
            writer.eof().await?;
            anyhow::Ok(())
        };
        let read = async {
            let mut output = CommandOutput::default();
            while let Some(message) = reader.wait().await {
                match message {
                    ChannelMsg::Data { data } => output.stdout.extend_from_slice(&data),
                    ChannelMsg::ExtendedData { data, ext: 1 } => {
                        output.stderr.extend_from_slice(&data)
                    }
                    ChannelMsg::ExitStatus { exit_status } => output.status = Some(exit_status),
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }
            output
        };
        let (write_result, output) = futures::join!(write, read);
        log::debug!(
            "ssh {command:?}: status {:?}, stdout {:?}, stderr {:?}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        anyhow::ensure!(
            output.status == Some(0),
            "failed to run command {command:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        write_result.with_context(|| format!("writing stdin for command {command:?}"))?;
        Ok(output)
    }

    /// Runs `command` on the host in a pseudo-terminal, like `ssh -t`, and relays its input,
    /// its output and the size of the terminal until the channel closes.
    async fn start_pty(&self, command: String) -> Result<RemotePty> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("opening an SSH channel")?;
        // The terminal sends its size once it lays out its first frame.
        channel
            .request_pty(false, "xterm-256color", 80, 24, 0, 0, &[])
            .await?;
        channel.exec(true, command).await?;
        let (mut reader, writer) = channel.split();
        let (output_tx, output) = mpsc::unbounded();
        let (input, input_rx) = mpsc::unbounded();
        let (resize, resize_rx) = mpsc::unbounded();
        let (exit_code_tx, exit_code) = oneshot::channel();

        // Reading and writing run concurrently: `russh` delivers the messages of a channel
        // through a bounded queue, so the output must keep flowing while the input waits for
        // the host to accept more data.
        let read = async move {
            let mut exit_code = None;
            while let Some(message) = reader.wait().await {
                match message {
                    ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                        output_tx.unbounded_send(data.to_vec()).ok();
                    }
                    ChannelMsg::ExitStatus { exit_status } => {
                        exit_code = i32::try_from(exit_status).ok();
                    }
                    ChannelMsg::ExitSignal { signal_name, .. } => {
                        log::info!("terminal command killed by signal {signal_name:?}");
                    }
                    ChannelMsg::Failure => {
                        log::error!("the host refused to start the terminal command");
                    }
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }
            exit_code
        };

        enum Request {
            Resize((u16, u16)),
            Input(Vec<u8>),
            InputClosed,
        }
        let input_requests = input_rx
            .map(Request::Input)
            .chain(futures::stream::iter([Request::InputClosed]));
        // A new size applies to the input that follows it.
        let mut requests = futures::stream::select_with_strategy(
            resize_rx.map(Request::Resize),
            input_requests,
            |_: &mut ()| futures::stream::PollNext::Left,
        );
        let write = async move {
            while let Some(request) = requests.next().await {
                let result = match request {
                    Request::Resize((columns, rows)) => {
                        writer
                            .window_change(columns.into(), rows.into(), 0, 0)
                            .await
                    }
                    Request::Input(input) => writer.data_bytes(input).await,
                    // Like closing the terminal of `ssh -t`, which hangs up the command. The
                    // host closes the channel once the command exits. Closing it here would
                    // lose the end of the output and the exit status, which `russh` drops for
                    // a channel that the client closed.
                    Request::InputClosed => match writer.signal(Sig::HUP).await {
                        Ok(()) => writer.eof().await,
                        Err(error) => Err(error),
                    },
                };
                if let Err(error) = result {
                    log::debug!("writing to the terminal channel: {error}");
                }
            }
        };

        self.runtime.spawn(async move {
            let exit_code = match futures::future::select(pin!(read), pin!(write)).await {
                futures::future::Either::Left((exit_code, _)) => exit_code,
                futures::future::Either::Right(((), read)) => read.await,
            };
            if let Some(exit_code) = exit_code {
                exit_code_tx.send(exit_code).ok();
            }
        });
        Ok(RemotePty {
            output,
            input,
            resize,
            exit_code,
        })
    }

    async fn sftp(&self) -> Result<SftpSession> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("opening an SSH channel")?;
        channel.request_subsystem(true, "sftp").await?;
        spawn_on_tokio(&self.runtime, async move {
            let config = russh_sftp::client::Config {
                request_timeout_secs: SFTP_REQUEST_TIMEOUT.as_secs(),
                ..Default::default()
            };
            SftpSession::new_with_config(channel.into_stream(), config)
                .await
                .context("starting SFTP")
        })
        .await?
    }
}

#[derive(Default)]
struct CommandOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    status: Option<u32>,
}

impl SshSession for RusshSession {
    fn connection_options(&self) -> &SshConnectionOptions {
        &self.options
    }

    async fn run_command(
        &self,
        shell_kind: ShellKind,
        program: &str,
        args: &[impl AsRef<str>],
        _allow_pseudo_tty: bool,
    ) -> Result<String> {
        let output = self
            .exec(&remote_command(shell_kind, program, args), &[])
            .await?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    async fn run_command_with_input(
        &self,
        shell_kind: ShellKind,
        program: &str,
        args: &[impl AsRef<str>],
        input: &[u8],
    ) -> Result<String> {
        let output = self
            .exec(&remote_command(shell_kind, program, args), input)
            .await?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    async fn upload_file(&self, src_path: &Path, dest_path_str: &str) -> Result<()> {
        log::debug!("uploading file {src_path:?} to {dest_path_str:?}");
        let sftp = self.sftp().await?;
        let src_path = src_path.to_owned();
        let dest_path = dest_path_str.to_owned();
        spawn_on_tokio(&self.runtime, async move {
            upload_file(&sftp, &src_path, dest_path).await?;
            sftp.close().await.context("closing SFTP")
        })
        .await?
    }
}

async fn upload_file(sftp: &SftpSession, src_path: &Path, dest_path: String) -> Result<()> {
    let local_file = tokio::fs::File::open(src_path)
        .await
        .with_context(|| format!("failed to open {src_path:?}"))?;
    let mut remote_file = sftp
        .create(dest_path.clone())
        .await
        .with_context(|| format!("creating {dest_path} on the host"))?;
    tokio::io::copy_buf(
        &mut BufReader::with_capacity(256 * 1024, local_file),
        &mut remote_file,
    )
    .await
    .with_context(|| format!("uploading {src_path:?} to {dest_path}"))?;
    remote_file.shutdown().await?;
    Ok(())
}

async fn authenticate(
    handle: &mut client::Handle<ClientHandler>,
    destination: &Destination,
    local: &LocalEnvironment,
    delegate: &Arc<dyn RemoteClientDelegate>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let user = destination.user.as_str();
    let host = destination.host.as_str();
    let mut methods = match handle.authenticate_none(user).await? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure {
            remaining_methods, ..
        } => remaining_methods,
    };

    if methods.contains(&MethodKind::PublicKey) {
        for path in &destination.identity_files {
            let Some(key) = load_identity(path, local, delegate, cx).await? else {
                continue;
            };
            let hash_alg = if key.algorithm().is_rsa() {
                handle.best_supported_rsa_hash().await?.flatten()
            } else {
                None
            };
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
            match handle.authenticate_publickey(user, key).await? {
                AuthResult::Success => return Ok(()),
                AuthResult::Failure {
                    remaining_methods, ..
                } => methods = remaining_methods,
            }
            if !methods.contains(&MethodKind::PublicKey) {
                break;
            }
        }
    }

    if methods.contains(&MethodKind::KeyboardInteractive) {
        'attempts: for _ in 0..PROMPT_ATTEMPTS {
            let mut response = handle
                .authenticate_keyboard_interactive_start(user, None)
                .await?;
            loop {
                match response {
                    KeyboardInteractiveAuthResponse::Success => return Ok(()),
                    KeyboardInteractiveAuthResponse::Failure {
                        remaining_methods, ..
                    } => {
                        methods = remaining_methods;
                        if methods.contains(&MethodKind::KeyboardInteractive) {
                            continue 'attempts;
                        } else {
                            break 'attempts;
                        }
                    }
                    KeyboardInteractiveAuthResponse::InfoRequest {
                        name,
                        instructions,
                        prompts,
                    } => {
                        let mut answers = Vec::with_capacity(prompts.len());
                        for prompt in prompts {
                            let text = [name.trim(), instructions.trim()]
                                .into_iter()
                                .filter(|text| !text.is_empty())
                                .chain([format!("({user}@{host}) {}", prompt.prompt).as_str()])
                                .collect::<Vec<_>>()
                                .join("\n");
                            answers.push(ask(delegate, text, cx).await?);
                        }
                        response = handle
                            .authenticate_keyboard_interactive_respond(answers)
                            .await?;
                    }
                }
            }
        }
    }

    if methods.contains(&MethodKind::Password) {
        for _ in 0..PROMPT_ATTEMPTS {
            let password = ask(delegate, format!("{user}@{host}'s password: "), cx).await?;
            match handle.authenticate_password(user, password).await? {
                AuthResult::Success => return Ok(()),
                AuthResult::Failure {
                    remaining_methods, ..
                } => methods = remaining_methods,
            }
            if !methods.contains(&MethodKind::Password) {
                break;
            }
        }
    }

    bail!(
        "{user}@{host}: Permission denied ({}).",
        method_names(&methods)
    )
}

fn method_names(methods: &MethodSet) -> String {
    methods
        .iter()
        .map(<&'static str>::from)
        .collect::<Vec<_>>()
        .join(",")
}

/// Loads a private key, and asks for its passphrase when it has one. Returns `None` for a key
/// that does not exist, cannot be read, or whose passphrase the user does not give.
async fn load_identity(
    path: &Path,
    local: &LocalEnvironment,
    delegate: &Arc<dyn RemoteClientDelegate>,
    cx: &mut AsyncApp,
) -> Result<Option<PrivateKey>> {
    let load = |passphrase: Option<String>, cx: &mut AsyncApp| {
        let path = path.to_owned();
        cx.background_spawn(async move { keys::load_secret_key(path, passphrase.as_deref()) })
    };
    let display_path = local.display_path(path);
    match load(None, cx).await {
        Ok(key) => return Ok(Some(key)),
        Err(keys::Error::KeyIsEncrypted) => {}
        Err(keys::Error::IO(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            log::debug!("no identity file at {display_path}");
            return Ok(None);
        }
        Err(error) => {
            log::warn!("Load key \"{display_path}\": {error}");
            return Ok(None);
        }
    }

    let mut prompt = format!("Enter passphrase for key '{display_path}': ");
    for _ in 0..PROMPT_ATTEMPTS {
        let passphrase = ask(delegate, prompt, cx).await?;
        if passphrase.is_empty() {
            return Ok(None);
        }
        match load(Some(passphrase), cx).await {
            Ok(key) => return Ok(Some(key)),
            Err(error) => log::warn!("Load key \"{display_path}\": {error}"),
        }
        prompt = format!("Bad passphrase, try again for key '{display_path}': ");
    }
    Ok(None)
}

/// Forwards connections to a local port to a port that the host can reach, like `ssh -L`.
/// Stops when the returned value is dropped.
fn forward_port(session: &Arc<RusshSession>, forward: SshPortForwardOption) -> AbortOnDrop {
    let task = session.runtime.spawn({
        let session = session.clone();
        async move {
            let local_host = forward.local_host.as_deref().unwrap_or("localhost");
            let remote_host = forward
                .remote_host
                .clone()
                .unwrap_or_else(|| "localhost".to_owned());
            let listener =
                match tokio::net::TcpListener::bind((local_host, forward.local_port)).await {
                    Ok(listener) => listener,
                    Err(error) => {
                        log::error!(
                            "cannot forward port {local_host}:{}: {error}",
                            forward.local_port
                        );
                        return;
                    }
                };
            loop {
                let (mut stream, originator) = match listener.accept().await {
                    Ok(connection) => connection,
                    Err(error) => {
                        log::error!("accepting a forwarded connection: {error}");
                        continue;
                    }
                };
                let session = session.clone();
                let remote_host = remote_host.clone();
                let remote_port = forward.remote_port;
                tokio::spawn(async move {
                    let result = async {
                        let channel = session
                            .handle
                            .channel_open_direct_tcpip(
                                remote_host.as_str(),
                                remote_port.into(),
                                originator.ip().to_string(),
                                originator.port().into(),
                            )
                            .await?;
                        tokio::io::copy_bidirectional(&mut stream, &mut channel.into_stream())
                            .await?;
                        anyhow::Ok(())
                    }
                    .await;
                    if let Err(error) = result {
                        log::warn!("forwarding to {remote_host}:{remote_port}: {error:#}");
                    }
                });
            }
        }
    });
    AbortOnDrop(task.abort_handle())
}

/// Runs a future on the Tokio runtime of Zed, which `russh` needs, and cancels it when the
/// returned future is dropped.
fn spawn_on_tokio<T, F>(
    runtime: &tokio::runtime::Handle,
    future: F,
) -> impl Future<Output = Result<T>> + use<T, F>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let task = runtime.spawn(future);
    let abort = AbortOnDrop(task.abort_handle());
    async move {
        let result = task.await.context("SSH task failed");
        drop(abort);
        result
    }
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use rpc::proto;
    use std::collections::VecDeque;

    fn local_environment(home_dir: &Path) -> LocalEnvironment {
        LocalEnvironment {
            home_dir: home_dir.to_owned(),
            known_hosts_file: home_dir.join("known_hosts"),
            user: Some("local".to_owned()),
        }
    }

    fn options(host: &str, args: &[&str]) -> SshConnectionOptions {
        SshConnectionOptions {
            host: host.into(),
            args: Some(args.iter().map(|arg| arg.to_string()).collect()),
            ..SshConnectionOptions::default()
        }
    }

    #[test]
    fn test_destination_reads_ssh_arguments() -> Result<()> {
        let local = local_environment(Path::new("/home/app"));
        let destination = Destination::new(
            &options(
                "example.com",
                &[
                    "-i",
                    "~/keys/work",
                    "-p2200",
                    "-o",
                    "User=alice",
                    "-oIdentityFile .ssh/other",
                    "-l",
                    "bob",
                    "-o",
                    "UserKnownHostsFile=~/hosts /etc/hosts2",
                    "-o",
                    "ConnectTimeout=5",
                    "-o",
                    "LocalForward 8080 localhost:80",
                    "-L",
                    "9000:db:5432",
                    "-C",
                    "-o",
                    "ServerAliveInterval=30",
                    "-c",
                    "aes256-gcm@openssh.com",
                    "-o",
                    "ProxyJump=none",
                ],
            ),
            &local,
        )?;
        assert_eq!(
            destination,
            Destination {
                host: "example.com".to_owned(),
                port: 2200,
                user: "alice".to_owned(),
                identity_files: vec![
                    PathBuf::from("/home/app/keys/work"),
                    PathBuf::from("/home/app/.ssh/other"),
                ],
                known_hosts_file: PathBuf::from("/home/app/hosts"),
                connect_timeout: Duration::from_secs(5),
                port_forwards: vec![
                    SshPortForwardOption {
                        local_host: None,
                        local_port: 8080,
                        remote_host: Some("localhost".to_owned()),
                        remote_port: 80,
                    },
                    SshPortForwardOption {
                        local_host: None,
                        local_port: 9000,
                        remote_host: Some("db".to_owned()),
                        remote_port: 5432,
                    },
                ],
            }
        );
        Ok(())
    }

    #[test]
    fn test_destination_prefers_connection_fields_and_defaults() -> Result<()> {
        let local = local_environment(Path::new("/home/app"));
        let mut connection = options("10.0.0.2", &["-p", "2200", "-l", "bob"]);
        connection.port = Some(2222);
        connection.username = Some("carol".to_owned());
        connection.connection_timeout = Some(3);
        let destination = Destination::new(&connection, &local)?;
        assert_eq!(destination.port, 2222);
        assert_eq!(destination.user, "carol");
        assert_eq!(destination.connect_timeout, Duration::from_secs(3));
        assert_eq!(
            destination.identity_files,
            ["id_rsa", "id_ecdsa", "id_ed25519"]
                .map(|name| PathBuf::from("/home/app/.ssh").join(name))
        );
        assert_eq!(destination.known_hosts_file, local.known_hosts_file);

        let destination = Destination::new(&options("example.com", &[]), &local)?;
        assert_eq!(destination.port, 22);
        assert_eq!(destination.user, "local");
        assert_eq!(destination.connect_timeout, DEFAULT_CONNECT_TIMEOUT);

        let no_user = LocalEnvironment {
            user: None,
            ..local_environment(Path::new("/home/app"))
        };
        assert_eq!(
            Destination::new(&options("example.com", &[]), &no_user)
                .unwrap_err()
                .to_string(),
            "No user name for example.com. Add one to the connection, as in user@example.com."
        );
        Ok(())
    }

    #[test]
    fn test_destination_rejects_proxies() {
        let local = local_environment(Path::new("/home/app"));
        for args in [
            &["-J", "jump.example.com"][..],
            &["-o", "ProxyJump=jump.example.com"],
            &["-oProxyCommand nc %h %p"],
        ] {
            let error = Destination::new(&options("example.com", args), &local).unwrap_err();
            assert!(
                error.to_string().contains("does not support the Proxy"),
                "{args:?}: {error}"
            );
        }
        assert!(Destination::new(&options("example.com", &["-i"]), &local).is_err());
        assert!(Destination::new(&options("example.com", &["host2"]), &local).is_err());
    }

    #[test]
    fn test_host_key_messages_match_ssh() -> Result<()> {
        let key = keys::parse_public_key_base64(
            "AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ",
        )?;
        assert_eq!(
            unknown_host_key_prompt("127.0.0.1", 2222, "127.0.0.1:2222".parse()?, &key),
            "The authenticity of host '[127.0.0.1]:2222 ([127.0.0.1]:2222)' can't be established.\n\
             ED25519 key fingerprint is SHA256:T7SvZ2cslqpPj6nKzitCBHHlpVF3r3MvLwmFL0fk0IE.\n\
             This key is not known by any other names.\n\
             Are you sure you want to continue connecting (yes/no/[fingerprint])? "
        );
        assert!(
            unknown_host_key_prompt("example.com", 22, "[2001:db8::1]:22".parse()?, &key)
                .starts_with("The authenticity of host 'example.com (2001:db8::1)'")
        );
        let message = changed_host_key_message("example.com", 22, &key, "~/known_hosts", 3);
        assert!(message.starts_with("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!"));
        assert!(message.contains("Offending ED25519 key in ~/known_hosts:3\n"));
        assert!(message.ends_with("Host key verification failed."));
        Ok(())
    }

    #[test]
    fn test_display_path_is_relative_to_home() {
        let local = local_environment(Path::new("/container"));
        assert_eq!(
            local.display_path(Path::new("/container/.ssh/id_ed25519")),
            "~/.ssh/id_ed25519"
        );
        assert_eq!(local.display_path(Path::new("/etc/key")), "/etc/key");
    }

    /// Answers the prompts of a connection in order, and records them.
    struct TestDelegate {
        answers: Mutex<VecDeque<&'static str>>,
        prompts: Mutex<Vec<String>>,
    }

    impl TestDelegate {
        fn new(answers: impl IntoIterator<Item = &'static str>) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(answers.into_iter().collect()),
                prompts: Mutex::default(),
            })
        }

        fn take_prompts(&self) -> Vec<String> {
            std::mem::take(&mut self.prompts.lock())
        }
    }

    impl RemoteClientDelegate for TestDelegate {
        fn ask_password(
            &self,
            prompt: String,
            tx: oneshot::Sender<askpass::EncryptedPassword>,
            _cancellation: oneshot::Receiver<()>,
            _cx: &mut AsyncApp,
        ) {
            self.prompts.lock().push(prompt);
            if let Some(answer) = self.answers.lock().pop_front() {
                tx.send(askpass::EncryptedPassword::try_from(answer).unwrap())
                    .ok();
            }
        }

        fn get_download_url(
            &self,
            _platform: crate::RemotePlatform,
            _release_channel: ReleaseChannel,
            _version: Option<semver::Version>,
            _cx: &mut AsyncApp,
        ) -> Task<Result<Option<String>>> {
            unreachable!()
        }

        fn download_server_binary_locally(
            &self,
            _platform: crate::RemotePlatform,
            _release_channel: ReleaseChannel,
            _version: Option<semver::Version>,
            _cx: &mut AsyncApp,
        ) -> Task<Result<PathBuf>> {
            unreachable!()
        }

        fn set_status(&self, _status: Option<&str>, _cx: &mut AsyncApp) {}
    }

    /// The `sshd` of the system, run as the current user on a free port of the loopback
    /// interface. It only accepts the key of the test client, and gives the sessions a home
    /// directory of their own.
    #[cfg(target_os = "macos")]
    struct TestSshd {
        dir: tempfile::TempDir,
        port: u16,
        _process: smol::process::Child,
    }

    #[cfg(target_os = "macos")]
    impl TestSshd {
        fn start() -> Result<Self> {
            let dir = tempfile::tempdir()?;
            let path = dir.path();
            for directory in ["client/.ssh", "remote"] {
                std::fs::create_dir_all(path.join(directory))?;
            }
            ssh_keygen(&path.join("host_key"), "")?;
            ssh_keygen(&path.join("client/.ssh/id_ed25519"), "secret")?;
            std::fs::copy(
                path.join("client/.ssh/id_ed25519.pub"),
                path.join("authorized_keys"),
            )?;
            let port = std::net::TcpListener::bind("127.0.0.1:0")?
                .local_addr()?
                .port();
            let path = path.canonicalize()?;
            let remote_home = path.join("remote");
            std::fs::write(
                path.join("sshd_config"),
                format!(
                    "Port {port}\n\
                     ListenAddress 127.0.0.1\n\
                     HostKey {host_key}\n\
                     PidFile {pid_file}\n\
                     AuthorizedKeysFile {authorized_keys}\n\
                     PasswordAuthentication no\n\
                     KbdInteractiveAuthentication no\n\
                     UsePAM no\n\
                     StrictModes no\n\
                     AllowTcpForwarding yes\n\
                     SetEnv HOME={remote_home}\n\
                     Subsystem sftp /usr/libexec/sftp-server -d {remote_home}\n",
                    host_key = path.join("host_key").display(),
                    pid_file = path.join("sshd.pid").display(),
                    authorized_keys = path.join("authorized_keys").display(),
                    remote_home = remote_home.display(),
                ),
            )?;
            let process = smol::process::Command::new("/usr/sbin/sshd")
                .args(["-D", "-e", "-f"])
                .arg(path.join("sshd_config"))
                .stderr(smol::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()?;
            let sshd = Self {
                dir,
                port,
                _process: process,
            };
            for _ in 0..100 {
                if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                    return Ok(sshd);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            bail!("sshd did not start")
        }

        fn path(&self) -> PathBuf {
            self.dir.path().canonicalize().unwrap()
        }
    }

    /// Generates an Ed25519 key pair with one KDF round, which keeps the passphrase quick to
    /// check in debug builds.
    #[cfg(target_os = "macos")]
    fn ssh_keygen(file: &Path, passphrase: &str) -> Result<()> {
        let status = smol::block_on(
            smol::process::Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-a", "1", "-N", passphrase, "-f"])
                .arg(file)
                .status(),
        )?;
        anyhow::ensure!(status.success(), "ssh-keygen failed");
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    async fn test_connection_to_sshd(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(gpui_tokio::init);
        let sshd = TestSshd::start().unwrap();
        let path = sshd.path();
        let local = LocalEnvironment {
            home_dir: path.join("client"),
            known_hosts_file: path.join("client/known_hosts"),
            user: std::env::var("USER").ok(),
        };
        let options = SshConnectionOptions {
            host: "127.0.0.1".into(),
            port: Some(sshd.port),
            ..SshConnectionOptions::default()
        };
        let destination = Destination::new(&options, &local).unwrap();
        let mut cx = cx.to_async();
        let connect = async |answers: &[&'static str], cx: &mut AsyncApp| {
            let test_delegate = TestDelegate::new(answers.iter().copied());
            let delegate: Arc<dyn RemoteClientDelegate> = test_delegate.clone();
            let session =
                RusshSession::connect(options.clone(), &destination, &local, &delegate, cx).await;
            (session, test_delegate.take_prompts())
        };

        // The first connection asks to confirm the host key, then for the passphrase.
        let (session, prompts) = connect(&["no"], &mut cx).await;
        assert_eq!(
            format!("{:#}", session.err().unwrap()),
            "Host key verification failed."
        );
        assert_eq!(prompts.len(), 1);
        assert!(!local.known_hosts_file.exists());

        let (session, prompts) = connect(&["yes", "wrong", "secret"], &mut cx).await;
        let session = session.unwrap();
        let host_name = format!("[127.0.0.1]:{}", sshd.port);
        assert!(
            prompts[0].starts_with(&format!(
                "The authenticity of host '{host_name} ({host_name})' can't be established.\n\
                 ED25519 key fingerprint is SHA256:"
            )),
            "{prompts:?}"
        );
        assert_eq!(
            &prompts[1..],
            [
                "Enter passphrase for key '~/.ssh/id_ed25519': ",
                "Bad passphrase, try again for key '~/.ssh/id_ed25519': ",
            ]
        );
        let known_hosts = std::fs::read_to_string(&local.known_hosts_file).unwrap();
        assert!(
            known_hosts
                .lines()
                .any(|line| line.starts_with(&format!("{host_name} ssh-ed25519 "))),
            "{known_hosts}"
        );

        // Known hosts are not confirmed again, and a key with an empty passphrase is skipped.
        let (other_session, prompts) = connect(&[""], &mut cx).await;
        assert_eq!(
            format!("{:#}", other_session.err().unwrap()),
            format!(
                "{}@127.0.0.1: Permission denied (publickey).",
                destination.user
            )
        );
        assert_eq!(prompts, ["Enter passphrase for key '~/.ssh/id_ed25519': "]);

        // Commands run in the home directory of the session, with their input.
        let host = session.probe_host(None).await.unwrap();
        assert_eq!(host.platform.os, RemoteOs::MacOs);
        assert_eq!(host.path_style, PathStyle::Unix);
        assert_eq!(
            host.home_dir.as_deref(),
            Some(path.join("remote").to_str().unwrap())
        );
        let input = vec![b'x'; 1024 * 1024];
        let output = session
            .run_command_with_input(ShellKind::Posix, "wc", &["-c"], &input)
            .await
            .unwrap();
        assert_eq!(output.trim(), "1048576");
        let error = session
            .run_command(
                ShellKind::Posix,
                "sh",
                &["-c", "echo failure >&2; exit 3"],
                false,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().ends_with(": failure\n"), "{error}");

        // A remote server is only recognized by the digest that is stored next to its source.
        let installer = RemoteServerInstaller {
            session: &session,
            platform: host.platform,
            shell_kind: host.shell_kind,
        };
        std::fs::write(path.join("remote/installed server"), "abc").unwrap();
        let installed = RelPath::from_unix_str("installed server").unwrap();
        let missing = RelPath::from_unix_str("missing").unwrap();
        let source = path.join("server.gz");
        let digest_path = path.join("server.gz.sha256");
        assert!(!installer.server_binary_matches(installed, &source).await);
        std::fs::write(
            &digest_path,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
        )
        .unwrap();
        assert!(installer.server_binary_matches(installed, &source).await);
        assert!(!installer.server_binary_matches(missing, &source).await);
        std::fs::write(path.join("remote/installed server"), "abd").unwrap();
        assert!(!installer.server_binary_matches(installed, &source).await);
        std::fs::write(&digest_path, "").unwrap();
        assert!(!installer.server_binary_matches(installed, &source).await);

        // A fake remote server that echoes the messages of the proxy, uploaded with SFTP.
        let fake_server = path.join("fake-server");
        std::fs::write(
            &fake_server,
            "#!/bin/sh\necho 'proxy started' >&2\nexec cat\n",
        )
        .unwrap();
        session
            .run_command(ShellKind::Posix, "mkdir", &["-p", "bin"], false)
            .await
            .unwrap();
        session
            .upload_file(&fake_server, "bin/fake-server")
            .await
            .unwrap();
        session
            .run_command(
                ShellKind::Posix,
                "chmod",
                &["755", "bin/fake-server"],
                false,
            )
            .await
            .unwrap();
        let connection = RusshRemoteConnection {
            session: Arc::new(session),
            host,
            remote_binary_path: Some(Arc::from(
                RelPath::from_unix_str("bin/fake-server").unwrap(),
            )),
            killed: AtomicBool::new(false),
            port_forwards: Mutex::default(),
        };
        let delegate: Arc<dyn RemoteClientDelegate> = TestDelegate::new([]);
        let (incoming_tx, mut incoming_rx) = mpsc::unbounded();
        let (outgoing_tx, outgoing_rx) = mpsc::unbounded();
        let (activity_tx, _activity_rx) = mpsc::channel(1);
        let proxy = connection.start_proxy(
            "test".to_owned(),
            false,
            incoming_tx,
            outgoing_rx,
            activity_tx,
            delegate,
            &mut cx,
        );
        for id in [1, 2] {
            outgoing_tx
                .unbounded_send(Envelope {
                    id,
                    payload: Some(proto::envelope::Payload::Ping(proto::Ping {})),
                    ..Envelope::default()
                })
                .unwrap();
            let echoed = incoming_rx.next().await.unwrap();
            assert_eq!(echoed.id, id);
            assert!(matches!(
                echoed.payload,
                Some(proto::envelope::Payload::Ping(_))
            ));
        }

        // Directories are uploaded with their contents.
        let extension = path.join("extension");
        std::fs::create_dir_all(extension.join("grammars")).unwrap();
        std::fs::write(extension.join("extension.toml"), "id = \"test\"\n").unwrap();
        std::fs::write(extension.join("grammars/test.wasm"), [0, 1, 2]).unwrap();
        cx.update(|cx| {
            connection.upload_directory(
                extension,
                RemotePathBuf::new("uploaded".to_owned(), PathStyle::Unix),
                cx,
            )
        })
        .await
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(path.join("remote/uploaded/extension.toml")).unwrap(),
            "id = \"test\"\n"
        );
        assert_eq!(
            std::fs::read(path.join("remote/uploaded/grammars/test.wasm")).unwrap(),
            [0, 1, 2]
        );
        assert!(
            connection
                .build_command(
                    Some("ls".to_owned()),
                    &[],
                    &HashMap::default(),
                    None,
                    None,
                    crate::Interactive::No
                )
                .is_err()
        );

        // Local ports are forwarded through the session, like `ssh -L`.
        let echo_server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_port = echo_server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};
            let (mut stream, _) = echo_server.accept().unwrap();
            let mut message = [0; 5];
            stream.read_exact(&mut message).unwrap();
            stream.write_all(&message).unwrap();
        });
        let local_port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        connection.port_forwards.lock().push(forward_port(
            &connection.session,
            SshPortForwardOption {
                local_host: Some("127.0.0.1".to_owned()),
                local_port,
                remote_host: Some("127.0.0.1".to_owned()),
                remote_port: echo_port,
            },
        ));
        let mut stream = (0..100)
            .find_map(|_| {
                std::net::TcpStream::connect(("127.0.0.1", local_port))
                    .inspect_err(|_| std::thread::sleep(Duration::from_millis(20)))
                    .ok()
            })
            .unwrap();
        {
            use std::io::{Read as _, Write as _};
            stream.write_all(b"hello").unwrap();
            let mut echoed = [0; 5];
            stream.read_exact(&mut echoed).unwrap();
            assert_eq!(&echoed, b"hello");
        }

        // Killing the connection ends the proxy and the port forwards.
        assert!(!connection.has_been_killed());
        connection.kill().await.unwrap();
        assert!(connection.has_been_killed());
        assert!(proxy.await.is_err());
        assert!(connection.port_forwards.lock().is_empty());

        // A host key that differs from the known one is refused.
        let other_key = path.join("other_key");
        ssh_keygen(&other_key, "").unwrap();
        let other_key = std::fs::read_to_string(other_key.with_extension("pub")).unwrap();
        std::fs::write(&local.known_hosts_file, format!("{host_name} {other_key}")).unwrap();
        let (session, prompts) = connect(&[], &mut cx).await;
        let error = format!("{:#}", session.err().unwrap());
        assert!(
            error.starts_with("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!")
                && error.contains("Offending ED25519 key in ~/known_hosts:1\n"),
            "{error}"
        );
        assert!(prompts.is_empty());
    }

    /// A phone that changes networks, or a VPN that changes routes, stalls the connection for a
    /// while without closing it.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    async fn test_upload_survives_stalled_host(cx: &mut TestAppContext) {
        // Longer than the default request timeout of `russh-sftp`, which is 10 seconds.
        const STALL: Duration = Duration::from_secs(12);
        const FILE_SIZE: usize = 64 * 1024 * 1024;

        cx.executor().allow_parking();
        cx.update(gpui_tokio::init);
        let sshd = TestSshd::start().unwrap();
        let path = sshd.path();
        let local = LocalEnvironment {
            home_dir: path.join("client"),
            known_hosts_file: path.join("client/known_hosts"),
            user: std::env::var("USER").ok(),
        };
        let options = SshConnectionOptions {
            host: "127.0.0.1".into(),
            port: Some(sshd.port),
            ..SshConnectionOptions::default()
        };
        let destination = Destination::new(&options, &local).unwrap();
        let mut cx = cx.to_async();
        let delegate: Arc<dyn RemoteClientDelegate> = TestDelegate::new(["yes", "secret"]);
        let session = RusshSession::connect(options, &destination, &local, &delegate, &mut cx)
            .await
            .unwrap();

        let source = path.join("source");
        let contents = (0..FILE_SIZE)
            .map(|index| (index / 1024) as u8)
            .collect::<Vec<_>>();
        std::fs::write(&source, &contents).unwrap();

        // Suspends the SFTP server of this test once the upload has started.
        let uploaded = path.join("remote/uploaded");
        let sftp_server = format!("sftp-server -d {}", path.join("remote").display());
        let stall = std::thread::spawn({
            let uploaded = uploaded.clone();
            move || {
                let signal_sftp_server = |signal: &str| {
                    let status = smol::block_on(
                        smol::process::Command::new("/usr/bin/pkill")
                            .args([signal, "-f", &sftp_server])
                            .status(),
                    );
                    assert!(status.unwrap().success(), "pkill {signal} failed");
                };
                let uploaded_size =
                    || std::fs::metadata(&uploaded).map_or(0, |metadata| metadata.len());
                for _ in 0..10_000 {
                    if uploaded_size() > 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                signal_sftp_server("-STOP");
                let size_when_stalled = uploaded_size();
                std::thread::sleep(STALL);
                signal_sftp_server("-CONT");
                size_when_stalled
            }
        });

        let result = session.upload_file(&source, "uploaded").await;
        let size_when_stalled = stall.join().unwrap();
        assert!((1..FILE_SIZE as u64).contains(&size_when_stalled));
        result.unwrap();
        assert!(std::fs::read(&uploaded).unwrap() == contents);
    }

    /// Reads the output of `pty` into `text` until it contains `expected`.
    #[cfg(target_os = "macos")]
    async fn read_pty_until(pty: &mut RemotePty, text: &mut String, expected: &str) {
        while !text.contains(expected) {
            let output = pty
                .output
                .next()
                .await
                .unwrap_or_else(|| panic!("the PTY closed before {expected:?}: {text:?}"));
            text.push_str(&String::from_utf8_lossy(&output));
        }
    }

    #[cfg(target_os = "macos")]
    #[gpui::test]
    async fn test_staged_command_in_pty(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        cx.executor().allow_parking();
        cx.update(gpui_tokio::init);
        let sshd = TestSshd::start().unwrap();
        let path = sshd.path();
        let local = LocalEnvironment {
            home_dir: path.join("client"),
            known_hosts_file: path.join("client/known_hosts"),
            user: std::env::var("USER").ok(),
        };
        let options = SshConnectionOptions {
            host: "127.0.0.1".into(),
            port: Some(sshd.port),
            ..SshConnectionOptions::default()
        };
        let destination = Destination::new(&options, &local).unwrap();
        let mut cx = cx.to_async();
        let delegate: Arc<dyn RemoteClientDelegate> = TestDelegate::new(["yes", "secret"]);
        let session = RusshSession::connect(options, &destination, &local, &delegate, &mut cx)
            .await
            .unwrap();
        let host = session.probe_host(None).await.unwrap();

        // A fake launcher that shows its arguments, its directory, the size of its terminal
        // and a line of its input.
        let launcher = path.join("remote/bin/fake-server");
        std::fs::create_dir_all(path.join("remote/bin")).unwrap();
        std::fs::create_dir_all(path.join("remote/project")).unwrap();
        std::fs::write(
            &launcher,
            r#"#!/bin/sh
echo "args: $*"
echo "dir: $(pwd)"
echo "size: $(stty size)"
read line
echo "size: $(stty size)"
echo "read: $line"
exit 3
"#,
        )
        .unwrap();
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
        let connection = RusshRemoteConnection {
            session: Arc::new(session),
            host,
            remote_binary_path: Some(Arc::from(
                RelPath::from_unix_str("bin/fake-server").unwrap(),
            )),
            killed: AtomicBool::new(false),
            port_forwards: Mutex::default(),
        };
        let project = path.join("remote/project").display().to_string();
        let start_pty = |cx: &mut AsyncApp| {
            connection
                .start_staged_pty(Some(project.clone()), "/state/exec.sock", "token", cx)
                .expect("the connection should run staged commands in a PTY")
        };

        // The launcher runs in the working directory, in a terminal of the default size.
        let mut pty = start_pty(&mut cx).await.unwrap();
        let mut text = String::new();
        read_pty_until(&mut pty, &mut text, "size: 24 80\r\n").await;
        assert!(
            text.contains("args: exec --socket /state/exec.sock --token token\r\n"),
            "{text:?}"
        );
        assert!(text.contains(&format!("dir: {project}\r\n")), "{text:?}");

        // The terminal changes size before the input that follows, and the exit code of the
        // launcher is reported once the PTY closes.
        pty.resize.unbounded_send((100, 30)).unwrap();
        pty.input.unbounded_send(b"hello\r".to_vec()).unwrap();
        read_pty_until(&mut pty, &mut text, "read: hello\r\n").await;
        assert!(text.contains("size: 30 100\r\n"), "{text:?}");
        assert_eq!(pty.exit_code.await, Ok(3));
        assert_eq!(pty.output.next().await, None);

        // Closing the input hangs up the launcher, which exits without an exit code.
        let mut pty = start_pty(&mut cx).await.unwrap();
        let mut text = String::new();
        read_pty_until(&mut pty, &mut text, "size: 24 80\r\n").await;
        pty.input.close_channel();
        while pty.output.next().await.is_some() {}
        assert!(pty.exit_code.await.is_err());
    }
}
