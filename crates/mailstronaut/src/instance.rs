//! Makes a second launch show the window of the first, and takes mail links from other
//! applications.
//!
//! The store worker's existing profile lock remains the independent protection
//! against another bus/process opening the same data. No mail is opened here.

use std::{collections::HashMap, os::unix::ffi::OsStrExt as _, path::Path, time::Duration};

use async_channel::{Receiver, Sender, TrySendError};
use mailstronaut_core::mailto::Mailto;
use zbus::{Connection, OwnedVariant, Variant, fdo};

use crate::assistant::Desk;

const NAME: &str = include_str!("../../../assets/app-id");
const PATH: &str = "/io/github/eduardz1/Mailstronaut";
const INTERFACE: &str = "org.freedesktop.Application";
const PROFILE_KEY: &str = "io.github.eduardz1.Mailstronaut.profile";
const BACKGROUND_KEY: &str = "io.github.eduardz1.Mailstronaut.background";
/// How a desktop hands on its leave to come to the front, to `org.freedesktop.Application`.
const TOKEN_KEY: &str = "activation-token";
const ASSISTANT: &str = "io.github.eduardz1.Mailstronaut.Assistant";
const TIMEOUT: Duration = Duration::from_secs(10);
/// A first search loads the language model.
const ANSWER: Duration = Duration::from_secs(60);

/// Mail links waiting for the window. More than this at once is not a person clicking.
const MOST_LINKS: usize = 8;

/// Held for the entire foreground application lifetime.
pub struct Primary {
    connection: Connection,
    activations: Receiver<Option<String>>,
    links: Receiver<Mailto>,
}

impl Primary {
    /// One coalescing queue; activation never loads mail or changes Seen. With it may come the
    /// leave of the desktop to take the focus.
    pub fn activations(&self) -> Receiver<Option<String>> {
        self.activations.clone()
    }

    /// `mailto:` links from other applications, each followed by one activation.
    pub fn links(&self) -> Receiver<Mailto> {
        self.links.clone()
    }

    /// Losing the session bus retires this owner instead of leaving it invisible
    /// to future launches. The lock on the store still decides who may open it.
    pub fn disconnected(&self) -> impl std::future::Future<Output = ()> + 'static {
        let connection = self.connection.clone();
        async move { connection.closed().await }
    }

    /// Answer the assistants on this computer, as far as the configuration allows.
    pub async fn serve(&self, desk: Desk) -> zbus::Result<()> {
        self.connection
            .object_server()
            .at(PATH, Assistant(desk))
            .await
            .map(drop)
    }

    /// Refuse new requests and release ownership after the UI has stopped.
    pub async fn close(self) -> zbus::Result<()> {
        self.activations.close();
        self.connection.release_name(NAME).await?;
        self.connection.close().await
    }
}

struct Application {
    profile: Vec<u8>,
    activations: Sender<Option<String>>,
    links: Sender<Mailto>,
}

impl Application {
    /// A normal desktop call has no profile hint. Our executable adds one so that
    /// --config/--demo cannot silently use a different declaration.
    fn accept(&self, platform_data: &mut HashMap<String, OwnedVariant>) -> fdo::Result<()> {
        let Some(profile) = platform_data.remove(PROFILE_KEY) else {
            return Ok(());
        };
        let profile = Vec::<u8>::try_from(profile)
            .map_err(|_| fdo::Error::InvalidArgs("Invalid profile identity.".into()))?;
        if profile == self.profile {
            Ok(())
        } else {
            Err(fdo::Error::AccessDenied(
                "Mailstronaut is already running with another configuration.".into(),
            ))
        }
    }

    fn raise(&self, platform_data: &mut HashMap<String, OwnedVariant>) -> fdo::Result<()> {
        let token = platform_data
            .remove(TOKEN_KEY)
            .and_then(|token| String::try_from(token).ok());
        match self.activations.try_send(token) {
            Ok(()) | Err(TrySendError::Full(_)) => Ok(()),
            Err(TrySendError::Closed(_)) => Err(fdo::Error::Failed(
                "Mailstronaut is shutting down. Try again.".into(),
            )),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, mut platform_data: HashMap<String, OwnedVariant>) -> fdo::Result<()> {
        self.accept(&mut platform_data)?;
        if let Some(background) = platform_data.remove(BACKGROUND_KEY) {
            let background = bool::try_from(background)
                .map_err(|_| fdo::Error::InvalidArgs("Invalid launch mode.".into()))?;
            if background {
                return Ok(());
            }
        }
        self.raise(&mut platform_data)
    }

    /// Start a message from a `mailto:` link. Nothing is sent, and no other address is opened.
    fn open(
        &self,
        uris: Vec<String>,
        mut platform_data: HashMap<String, OwnedVariant>,
    ) -> fdo::Result<()> {
        self.accept(&mut platform_data)?;
        let link = uris
            .into_iter()
            .next()
            .and_then(|uri| Mailto::parse(&uri))
            .ok_or_else(|| fdo::Error::InvalidArgs("Not a usable mail link.".into()))?;
        self.links.try_send(link).map_err(|_| {
            fdo::Error::LimitsExceeded("Mailstronaut is busy with other links.".into())
        })?;
        self.raise(&mut platform_data)
    }
}

struct Assistant(Desk);

#[zbus::interface(name = "io.github.eduardz1.Mailstronaut.Assistant")]
impl Assistant {
    async fn ask(&self, request: String) -> fdo::Result<String> {
        self.0.ask(request).await.map_err(fdo::Error::Failed)
    }
}

/// Ask the running application a question for an assistant.
pub async fn ask(request: String) -> Result<String, String> {
    let connection = zbus::connection::Builder::session()
        .method_timeout(ANSWER)
        .build()
        .await
        .map_err(|_| "The session bus is unavailable.")?;
    let answer = connection
        .call_method(Some(NAME), PATH, Some(ASSISTANT), "Ask", &(request,))
        .await;
    match answer {
        Ok(answer) => answer
            .body()
            .deserialize()
            .map_err(|_| "Mailstronaut gave no usable answer.".into()),
        Err(zbus::Error::FDO(error)) => Err(match *error {
            fdo::Error::Failed(reason) => reason,
            fdo::Error::ServiceUnknown(_) => {
                "Mailstronaut is not running. Ask the user to open it.".into()
            }
            _ => "Mailstronaut did not answer. Try again.".into(),
        }),
        Err(_) => Err("Mailstronaut did not answer. Try again.".into()),
    }
}

/// Claim ownership, or forward this launch without starting another UI/backend.
pub async fn launch(
    config: Option<&Path>,
    demo: bool,
    background: bool,
    link: Option<String>,
) -> Result<Option<Primary>, &'static str> {
    let config = config.ok_or("Unable to find the folder for the configuration.")?;
    let absolute =
        std::path::absolute(config).map_err(|_| "Unable to resolve configuration path.")?;
    // Source identity is its declared location, not the current file target:
    // Home Manager may replace a symlink with a new generation while we run.
    let mut profile = vec![u8::from(demo)];
    profile.extend_from_slice(absolute.as_os_str().as_bytes());
    launch_profile_mode(profile, TIMEOUT, background, link).await
}

#[cfg(test)]
async fn launch_profile(
    profile: Vec<u8>,
    timeout: Duration,
) -> Result<Option<Primary>, &'static str> {
    launch_profile_mode(profile, timeout, false, None).await
}

async fn launch_profile_mode(
    profile: Vec<u8>,
    timeout: Duration,
    background: bool,
    link: Option<String>,
) -> Result<Option<Primary>, &'static str> {
    tokio::time::timeout(timeout, async {
        let (sender, activations) = async_channel::bounded(1);
        let (link_sender, links) = async_channel::bounded(MOST_LINKS);
        let connection = zbus::connection::Builder::session()
            .method_timeout(timeout)
            .max_queued(const { std::num::NonZeroUsize::new(16).expect("nonzero queue") })
            .serve_at(
                PATH,
                Application {
                    profile: profile.clone(),
                    activations: sender,
                    links: link_sender.clone(),
                },
            )
            .build()
            .await
            .map_err(|_| "The session bus is unavailable. Mailstronaut was not started.")?;
        match connection
            .request_name_with_flags(NAME, fdo::RequestNameFlags::DO_NOT_QUEUE)
            .await
        {
            Ok(fdo::RequestNameReply::PrimaryOwner | fdo::RequestNameReply::AlreadyOwner) => {
                                if let Some(link) = link.as_deref().and_then(Mailto::parse) {
                    _ = link_sender.try_send(link);
                }
                Ok(Some(Primary {
                    connection,
                    activations,
                    links,
                }))
            }
            Err(zbus::Error::NameTaken) => {
                let profile = OwnedVariant::try_from(Variant::from(profile))
                    .map_err(|_| "Unable to encode activation request.")?;
                let mut platform_data = HashMap::from([(PROFILE_KEY.to_owned(), profile), (BACKGROUND_KEY.to_owned(), OwnedVariant::from(background))]);
                if let Some(token) = std::env::var("XDG_ACTIVATION_TOKEN")
                    .ok()
                    .and_then(|token| OwnedVariant::try_from(Variant::from(token)).ok())
                {
                    platform_data.insert(TOKEN_KEY.to_owned(), token);
                }
                match link {
                    Some(link) => {
                        connection
                            .call_method(Some(NAME), PATH, Some(INTERFACE), "Open", &(vec![link], platform_data))
                            .await
                    }
                    None => {
                        connection
                            .call_method(Some(NAME), PATH, Some(INTERFACE), "Activate", &(platform_data,))
                            .await
                    }
                }
                    .and_then(|reply| reply.body().deserialize::<()>())
                    .map_err(|_| {
                        "Mailstronaut is already running. Activation failed or its configuration differs."
                    })?;
                Ok(None)
            }
            _ => Err("Unable to claim application ownership. Mailstronaut was not started."),
        }
    })
    .await
    .map_err(|_| "Application activation timed out. No second instance was started.")?
}

#[cfg(test)]
mod tests;
