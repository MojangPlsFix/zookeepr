//! The app's side of `zookeepr ssh-ask` (`zookeepr_proto::ssh_ask`): starts it for one sign-in, tells `ssh` how to reach it
//! and carries questions and answers. IO shell; what they mean is decided in `vm/ask.rs`.

use std::ffi::OsString;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::process::ChildStdin;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use zookeepr_proto::ssh_ask::{FromAsk, SOCKET_VAR, TOKEN_VAR, ToAsk, VERB};

use super::{Launch, THREAD_STACK};
use crate::signal::Signal;

/// What the listener told, for the one task that waits for it.
#[derive(Clone, Default)]
pub struct Told(Arc<Mutex<Vec<FromAsk>>>, Signal);

impl Told {
    fn push(&self, message: FromAsk) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(message);
        self.1.set();
    }

    /// Everything told since the last call, once there is something.
    pub async fn next(&self) -> Vec<FromAsk> {
        self.1.next().await;
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// A running listener. Dropping it ends it: its socket goes, and whoever still asks there gets no answer.
pub struct Asker {
    stdin: ChildStdin,
    vars: [(OsString, OsString); 4],
    told: Told,
}

impl Asker {
    /// Starts the `zookeepr` of this computer's own bridge, in the same environment, and waits until it listens.
    pub fn start(native: &Launch) -> io::Result<Asker> {
        let zookeepr = std::path::absolute(&native.program)?;
        let mut child = Launch {
            label: VERB.to_owned(),
            args: vec![VERB.into()],
            ..native.clone()
        }
        .start()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("no stdio pipes"));
        };
        let mut lines = BufReader::new(stdout).lines();
        let first = lines.next().transpose()?.unwrap_or_default();
        let Ok(FromAsk::Ready { socket, token }) = serde_json::from_str(&first) else {
            drop(stdin);
            let _ = child.wait();
            return Err(io::Error::other(format!(
                "{} {VERB} does not listen",
                zookeepr.display()
            )));
        };
        let told = Told::default();
        let tell = told.clone();
        thread::Builder::new()
            .name("zk-conn-ask".to_owned())
            .stack_size(THREAD_STACK)
            .spawn(move || {
                for line in lines.map_while(Result::ok) {
                    match serde_json::from_str(&line) {
                        Ok(message) => tell.push(message),
                        Err(err) => tracing::warn!(target: "bridge", "{VERB}: {err}"),
                    }
                }
                let _ = child.wait();
            })?;
        Ok(Asker {
            stdin,
            vars: [
                ("SSH_ASKPASS".into(), zookeepr.into()),
                // Also where `ssh` finds a terminal, and where it finds no display.
                ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
                (SOCKET_VAR.into(), socket.into()),
                (TOKEN_VAR.into(), token.into()),
            ],
            told,
        })
    }

    /// `launch` with the variables that bring the questions of its `ssh` here.
    pub fn serve(&self, mut launch: Launch) -> Launch {
        launch.env.extend(self.vars.iter().cloned());
        launch
    }

    pub fn told(&self) -> Told {
        self.told.clone()
    }

    /// Passes the user's answer on. A listener that is gone has nobody waiting for it.
    pub fn send(&mut self, message: &ToAsk) {
        let _ = self.stdin.write_all(&message.line());
    }
}
